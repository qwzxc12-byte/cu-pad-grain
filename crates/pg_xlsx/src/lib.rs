//! Excel(.xlsx) 쓰기: 시트, 칸(숫자·문자열·참거짓), 표시 형식, 열 폭, 고정 행, 병합, 자동 필터.
//!
//! 외부 crate 없이 표준 라이브러리와 이 작업 공간의 `pg_enc`(ZIP·Deflate)만 쓴다.
//! 보고서 crate가 "조건 요약, 이미지별 절편 길이, grain별 ECD, 설정" 같은 시트를 만들 때 쓴다.
//!
//! # 약속
//!
//! - **결정적이다.** 같은 내용이면 언제 만들어도, 칸을 어떤 순서로 넣어도 바이트까지 같은 파일이 나온다.
//!   현재 시각을 넣지 않는다(만든 시각은 [`Workbook::set_created`]로 받은 문자열만 적는다).
//!   ZIP 항목의 시각도 고정값이다.
//! - **잘못된 입력으로 panic하지 않는다.** [`Sheet::set`]처럼 결과를 돌려주지 않는 메서드에서 생긴 문제
//!   (행·열 한계 초과, NaN·무한대, 32767자를 넘는 문자열, 겹치는 병합 등)는 시트에 기록해 두었다가
//!   [`Workbook::to_bytes`]가 [`XlsxError`]로 돌려준다. 처음 생긴 문제 하나만 기록한다.
//!   바로 확인하려면 [`Sheet::error`]를 본다.
//! - **수식을 쓰지 않는다.** 문자열은 모두 공유 문자열(`t="s"`)로 들어가므로 `=`, `+`, `-`, `@`로
//!   시작해도 Excel이 수식으로 해석하지 않는다.
//! - NaN·무한대는 빈 칸으로 바꾸지 않고 오류로 돌려준다. 값이 없는 칸은 호출자가
//!   `Cell::text("미산출")`이나 [`Cell::empty`]로 정한다.
//! - 숫자는 Rust `f64`를 왕복 가능한 가장 짧은 십진 표기로 적는다(Excel이 같은 값으로 읽는다).
//!   다만 Excel은 비정규 수(약 2.2e-308보다 작은 0 아닌 수)를 0으로 읽고, [`Cell::int`]는 `f64`로 바꿔
//!   담으므로 2^53(약 9.0e15)을 넘는 정수는 가장 가까운 `f64`가 된다.
//! - XML에 쓸 수 없는 제어 문자(U+0000~U+001F 가운데 탭·줄바꿈을 뺀 것, U+FFFE, U+FFFF)와 줄 머리 복귀(CR)는
//!   Excel 방식 `_xHHHH_`로 적는다. 원래 문자열에 `_x0041_`처럼 이 꼴과 같은 부분이 있으면 앞의 `_`를
//!   `_x005F_`로 적어 Excel이 원래 글자 그대로 읽게 한다. (openpyxl 3.1은 `_xHHHH_`를 풀지 않고
//!   `x005F_`만 지우므로, 제어 문자나 `_xHHHH_` 꼴이 든 문자열은 openpyxl에서 원래와 다르게 보인다.)
//!
//! # 한계
//!
//! | 항목 | 한계 |
//! |---|---|
//! | 행 | 1,048,576 ([`MAX_ROWS`]) |
//! | 열 | 16,384 ([`MAX_COLS`], A~XFD) |
//! | 칸 문자열 | UTF-16 단위로 32,767자 ([`MAX_TEXT_LEN`]: 이모지 하나는 2자로 센다) |
//! | 시트 이름 | 1~31자, `\ / ? * [ ] :` 금지, 작은따옴표로 시작·끝 금지, `History` 금지, 대소문자 무시 중복 금지 |
//! | 열 폭 | 0~255 글자 |
//! | 소수 자릿수 | 0~30 (더 크면 30으로 줄인다) |
//!
//! # 예
//!
//! ```
//! use pg_xlsx::{Cell, NumFmt, Workbook};
//!
//! let mut wb = Workbook::new();
//! wb.set_properties("Cu pad grain size", "공정팀");
//! let i = wb.add_sheet("조건 요약")?;
//! let sheet = wb.sheet_mut(i).unwrap();
//! sheet.set_col_width(0, 16.0);
//! sheet.freeze_rows(1);
//! sheet.append_row(vec![Cell::text("조건").header(), Cell::text("평균 절편(µm)").header()]);
//! sheet.append_row(vec![Cell::text("기준"), Cell::number(1.234).fmt(NumFmt::Fixed(3))]);
//! sheet.append_row(vec![Cell::text("A"), Cell::text("미산출").warn()]);
//! sheet.autofilter(0, 0, 2, 1);
//! let bytes = wb.to_bytes()?;
//! assert_eq!(&bytes[..4], b"PK\x03\x04");
//! # Ok::<(), pg_xlsx::XlsxError>(())
//! ```
//!
//! # 꾸러미 구성
//!
//! `[Content_Types].xml`, `_rels/.rels`, `docProps/core.xml`, `docProps/app.xml`, `xl/workbook.xml`,
//! `xl/_rels/workbook.xml.rels`, `xl/styles.xml`, `xl/sharedStrings.xml`(문자열이 있을 때),
//! `xl/worksheets/sheetN.xml`. 글꼴은 맑은 고딕 11pt 하나다.

mod write;
mod xml;

use std::collections::BTreeMap;
use std::fmt;

/// 시트의 최대 행 수.
pub const MAX_ROWS: u32 = 1_048_576;
/// 시트의 최대 열 수(A~XFD).
pub const MAX_COLS: u32 = 16_384;
/// 칸 하나에 담을 수 있는 문자열 길이(UTF-16 단위).
pub const MAX_TEXT_LEN: usize = 32_767;
/// 시트 이름의 최대 길이(UTF-16 단위).
pub const MAX_SHEET_NAME_LEN: usize = 31;
/// 열 폭의 최대값(글자 수).
pub const MAX_COL_WIDTH: f64 = 255.0;
/// 표시 형식의 최대 소수 자릿수. 더 큰 값은 이 값으로 줄인다.
pub const MAX_DECIMALS: u8 = 30;
/// 한 통합 문서에 넣을 수 있는 시트 수(이 crate가 정한 상한).
pub const MAX_SHEETS: usize = 4_096;

// ---------------------------------------------------------------------------
// 오류
// ---------------------------------------------------------------------------

/// xlsx 만들기 실패 사유. 담긴 문장은 한국어이며 그대로 화면에 보여 줘도 된다.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XlsxError {
    /// 시트 이름이 규칙에 어긋나거나 이미 있는 이름과 같다.
    SheetName(String),
    /// 행·열 번호가 Excel 한계를 넘거나 범위가 잘못되었다.
    OutOfRange(String),
    /// 숫자가 NaN이나 무한대다.
    BadNumber(String),
    /// 문자열이 32767자를 넘는다.
    TextTooLong(String),
    /// 그 밖의 잘못된 값(열 폭, 겹치는 병합, 시각 형식, 시트 수 등).
    BadParam(String),
    /// 시트가 하나도 없다. Excel 파일에는 시트가 하나 이상 있어야 한다.
    NoSheets,
    /// ZIP으로 묶다가 실패했다(4GiB 한도 등).
    Zip(String),
}

impl fmt::Display for XlsxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            XlsxError::SheetName(m)
            | XlsxError::OutOfRange(m)
            | XlsxError::BadNumber(m)
            | XlsxError::TextTooLong(m)
            | XlsxError::BadParam(m)
            | XlsxError::Zip(m) => f.write_str(m),
            XlsxError::NoSheets => {
                f.write_str("Excel 파일에 시트가 하나도 없습니다. 시트를 하나 이상 넣어야 합니다.")
            }
        }
    }
}

impl std::error::Error for XlsxError {}

// ---------------------------------------------------------------------------
// 칸
// ---------------------------------------------------------------------------

/// 칸의 값.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Value {
    /// 빈 칸. 꾸밈이 없으면 파일에 적지 않는다.
    #[default]
    Empty,
    /// 문자열. 수식으로 해석되지 않는다.
    Text(String),
    /// 숫자. NaN·무한대는 오류다.
    Number(f64),
    /// 참·거짓.
    Bool(bool),
}

/// 숫자 표시 형식.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub enum NumFmt {
    /// Excel 기본(일반).
    #[default]
    General,
    /// 소수 자릿수를 고정한다. `Fixed(2)`는 `0.00`. 30을 넘으면 30으로 줄인다.
    Fixed(u8),
    /// 백분율. `Percent(1)`은 `0.0%`(0.123이 12.3%로 보인다). 30을 넘으면 30으로 줄인다.
    Percent(u8),
    /// 퍼센트포인트. `PercentPoint(1)`은 `0.0%"p"`(0.026이 2.6%p로 보인다). 비율 차이(%p)에 쓴다. 30을 넘으면
    /// 30으로 줄인다.
    PercentPoint(u8),
    /// 천 단위 구분 쉼표가 있는 정수 `#,##0`.
    Thousands,
}

/// 칸 꾸밈.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct Style {
    /// 굵은 글씨.
    pub bold: bool,
    /// 머리글: 굵은 글씨 + 옅은 파란 배경 + 아래 가는 테두리.
    pub header: bool,
    /// 주의: 옅은 주황 배경. `header`와 함께 켜면 배경은 주황이 된다.
    pub warn: bool,
    /// 칸 폭에 맞춰 줄 바꿈(문자열 안의 줄바꿈도 이것을 켜야 보인다).
    pub wrap: bool,
    /// 오른쪽 맞춤.
    pub align_right: bool,
    /// 숫자 표시 형식.
    pub fmt: NumFmt,
}

impl Style {
    /// 꾸밈이 하나도 없는지.
    pub fn is_plain(&self) -> bool {
        *self == Style::default()
    }
}

/// 칸 하나: 값과 꾸밈.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Cell {
    /// 값.
    pub value: Value,
    /// 꾸밈.
    pub style: Style,
}

impl Cell {
    /// 문자열 칸.
    pub fn text(s: impl Into<String>) -> Cell {
        Cell {
            value: Value::Text(s.into()),
            style: Style::default(),
        }
    }

    /// 숫자 칸. NaN·무한대는 넣을 때 오류로 기록된다.
    pub fn number(v: f64) -> Cell {
        Cell {
            value: Value::Number(v),
            style: Style::default(),
        }
    }

    /// 정수 칸. `f64`로 바꿔 담으므로 2^53을 넘는 정수는 가장 가까운 `f64`가 된다.
    pub fn int(v: i64) -> Cell {
        Cell::number(v as f64)
    }

    /// 참·거짓 칸.
    pub fn boolean(v: bool) -> Cell {
        Cell {
            value: Value::Bool(v),
            style: Style::default(),
        }
    }

    /// 빈 칸. 꾸밈을 붙이면(예: `Cell::empty().header()`) 값 없이 꾸밈만 적힌다.
    pub fn empty() -> Cell {
        Cell::default()
    }

    /// 굵은 글씨로.
    pub fn bold(mut self) -> Cell {
        self.style.bold = true;
        self
    }

    /// 머리글 꾸밈으로(굵게 + 옅은 배경 + 아래 테두리).
    pub fn header(mut self) -> Cell {
        self.style.header = true;
        self
    }

    /// 주의 꾸밈으로(옅은 주황 배경).
    pub fn warn(mut self) -> Cell {
        self.style.warn = true;
        self
    }

    /// 줄 바꿈을 켠다.
    pub fn wrap(mut self) -> Cell {
        self.style.wrap = true;
        self
    }

    /// 오른쪽 맞춤으로.
    pub fn align_right(mut self) -> Cell {
        self.style.align_right = true;
        self
    }

    /// 숫자 표시 형식을 정한다.
    pub fn fmt(mut self, fmt: NumFmt) -> Cell {
        self.style.fmt = fmt;
        self
    }

    /// 파일에 아무것도 적히지 않는 칸인지(값도 꾸밈도 없음).
    fn is_blank(&self) -> bool {
        matches!(self.value, Value::Empty) && self.style.is_plain()
    }
}

impl From<&str> for Cell {
    fn from(s: &str) -> Cell {
        Cell::text(s)
    }
}

impl From<String> for Cell {
    fn from(s: String) -> Cell {
        Cell::text(s)
    }
}

impl From<f64> for Cell {
    fn from(v: f64) -> Cell {
        Cell::number(v)
    }
}

impl From<i64> for Cell {
    fn from(v: i64) -> Cell {
        Cell::int(v)
    }
}

impl From<bool> for Cell {
    fn from(v: bool) -> Cell {
        Cell::boolean(v)
    }
}

// ---------------------------------------------------------------------------
// 칸 위치 표기
// ---------------------------------------------------------------------------

/// 0부터 세는 열 번호를 Excel 열 이름으로 바꾼다(0 -> `A`, 25 -> `Z`, 26 -> `AA`).
///
/// ```
/// assert_eq!(pg_xlsx::col_name(0), "A");
/// assert_eq!(pg_xlsx::col_name(27), "AB");
/// assert_eq!(pg_xlsx::col_name(16_383), "XFD");
/// ```
pub fn col_name(col: u32) -> String {
    let mut s = String::new();
    xml::push_col_name(&mut s, col);
    s
}

/// 0부터 세는 행·열을 Excel 칸 이름으로 바꾼다(`(0, 0)` -> `A1`).
///
/// ```
/// assert_eq!(pg_xlsx::cell_name(2, 1), "B3");
/// ```
pub fn cell_name(row: u32, col: u32) -> String {
    let mut s = String::new();
    xml::push_cell_ref(&mut s, row, col);
    s
}

// ---------------------------------------------------------------------------
// 시트
// ---------------------------------------------------------------------------

/// 칸 범위(양 끝 포함, 0부터 센다). 늘 `r0 <= r1`, `c0 <= c1`이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Range {
    pub(crate) r0: u32,
    pub(crate) c0: u32,
    pub(crate) r1: u32,
    pub(crate) c1: u32,
}

impl Range {
    fn overlaps(&self, other: &Range) -> bool {
        self.r0 <= other.r1 && other.r0 <= self.r1 && self.c0 <= other.c1 && other.c0 <= self.c1
    }
}

/// 시트 하나. [`Workbook::add_sheet`]로 만들고 [`Workbook::sheet_mut`]로 꺼내 쓴다.
#[derive(Debug, Clone)]
pub struct Sheet {
    name: String,
    /// 행 번호 -> (열 번호, 칸) 목록. 목록은 열 번호 순으로 정렬되어 있고 같은 열이 두 번 없다.
    rows: BTreeMap<u32, Vec<(u32, Cell)>>,
    /// [`Sheet::append_row`]가 다음에 쓸 행.
    next_row: u32,
    col_widths: BTreeMap<u32, f64>,
    freeze: u32,
    merges: Vec<Range>,
    autofilter: Option<Range>,
    error: Option<XlsxError>,
}

impl Sheet {
    fn new(name: String) -> Sheet {
        Sheet {
            name,
            rows: BTreeMap::new(),
            next_row: 0,
            col_widths: BTreeMap::new(),
            freeze: 0,
            merges: Vec::new(),
            autofilter: None,
            error: None,
        }
    }

    /// 시트 이름.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// 지금까지 기록된 첫 문제. 없으면 `None`. [`Workbook::to_bytes`]가 이 오류를 돌려준다.
    pub fn error(&self) -> Option<&XlsxError> {
        self.error.as_ref()
    }

    /// [`Sheet::append_row`]가 다음에 쓸 행 번호(지금까지 쓴 가장 아래 행 + 1).
    pub fn next_row(&self) -> u32 {
        self.next_row
    }

    /// 칸 하나를 읽는다. 없으면 `None`.
    pub fn get(&self, row: u32, col: u32) -> Option<&Cell> {
        let cells = self.rows.get(&row)?;
        let i = cells.binary_search_by_key(&col, |(c, _)| *c).ok()?;
        cells.get(i).map(|(_, cell)| cell)
    }

    fn record(&mut self, err: XlsxError) {
        if self.error.is_none() {
            self.error = Some(err);
        }
    }

    fn where_cell(&self, row: u32, col: u32) -> String {
        format!("시트 '{}'의 {} 칸", self.name, cell_name(row, col))
    }

    /// 행·열이 한계 안인지 확인하고, 넘으면 기록한다.
    fn check_pos(&mut self, row: u32, col: u32, what: &str) -> bool {
        if row < MAX_ROWS && col < MAX_COLS {
            return true;
        }
        let msg = format!(
            "시트 '{}': {what}의 위치(행 {}, 열 {})가 Excel 한계를 넘습니다. \
             행은 1~{MAX_ROWS}, 열은 1~{MAX_COLS}(A~XFD)이어야 합니다.",
            self.name,
            u64::from(row) + 1,
            u64::from(col) + 1,
        );
        self.record(XlsxError::OutOfRange(msg));
        false
    }

    /// 칸 값이 쓸 수 있는 것인지 확인하고, 아니면 기록한다.
    fn check_cell(&mut self, row: u32, col: u32, cell: &Cell) -> bool {
        match &cell.value {
            Value::Number(v) if !v.is_finite() => {
                let kind = if v.is_nan() { "NaN" } else { "무한대" };
                let msg = format!(
                    "{}: 숫자가 {kind}라서 쓸 수 없습니다. 값이 없으면 '미산출' 같은 문자열이나 빈 칸으로 넣으세요.",
                    self.where_cell(row, col)
                );
                self.record(XlsxError::BadNumber(msg));
                false
            }
            Value::Text(s) => {
                // UTF-16 단위 수는 UTF-8 바이트 수보다 클 수 없으므로 짧은 문자열은 세지 않는다.
                if s.len() > MAX_TEXT_LEN {
                    let n = s.encode_utf16().count();
                    if n > MAX_TEXT_LEN {
                        let msg = format!(
                            "{}: 문자열이 {n}자라서 Excel 한계 {MAX_TEXT_LEN}자를 넘습니다. 줄여서 넣으세요.",
                            self.where_cell(row, col)
                        );
                        self.record(XlsxError::TextTooLong(msg));
                        return false;
                    }
                }
                true
            }
            _ => true,
        }
    }

    /// 칸 하나를 쓴다(0부터 세는 행·열). 같은 자리에 있던 칸은 바뀐다.
    ///
    /// 꾸밈 없는 [`Cell::empty`]를 쓰면 그 칸을 지운다. 한계를 넘는 위치, NaN·무한대, 너무 긴 문자열은
    /// 쓰지 않고 오류로 기록한다.
    pub fn set(&mut self, row: u32, col: u32, cell: Cell) {
        if !self.check_pos(row, col, "칸") || !self.check_cell(row, col, &cell) {
            return;
        }
        self.next_row = self.next_row.max(row + 1);
        let blank = cell.is_blank();
        let cells = self.rows.entry(row).or_default();
        match cells.binary_search_by_key(&col, |(c, _)| *c) {
            Ok(i) => {
                if blank {
                    cells.remove(i);
                } else if let Some(slot) = cells.get_mut(i) {
                    slot.1 = cell;
                }
            }
            Err(i) => {
                if !blank {
                    cells.insert(i, (col, cell));
                }
            }
        }
        if cells.is_empty() {
            self.rows.remove(&row);
        }
    }

    /// 다음 빈 행([`Sheet::next_row`])의 A열부터 칸들을 쓰고 그 행 번호를 돌려준다.
    ///
    /// 빈 목록을 주어도 한 행을 차지한다(빈 행이 된다). 행이 한계를 넘거나 칸이 16384개를 넘으면
    /// 아무것도 쓰지 않고 오류로 기록한다(행 번호는 그대로 돌려준다).
    pub fn append_row(&mut self, cells: Vec<Cell>) -> u32 {
        let row = self.next_row;
        if !self.check_pos(row, 0, "덧붙일 행") {
            return row;
        }
        if cells.len() > MAX_COLS as usize {
            let msg = format!(
                "시트 '{}'의 {}행: 칸이 {}개라서 Excel 한계 {MAX_COLS}열을 넘습니다.",
                self.name,
                u64::from(row) + 1,
                cells.len()
            );
            self.record(XlsxError::OutOfRange(msg));
            return row;
        }
        self.next_row = row + 1;
        let mut out = Vec::with_capacity(cells.len());
        for (col, cell) in (0u32..).zip(cells) {
            if !cell.is_blank() && self.check_cell(row, col, &cell) {
                out.push((col, cell));
            }
        }
        if !out.is_empty() {
            self.rows.insert(row, out);
        }
        row
    }

    /// 열 폭을 글자 수로 정한다(0부터 세는 열). 기본 글꼴 숫자 `chars`개가 들어가는 폭이 된다.
    ///
    /// `chars`는 0~255여야 한다. 범위를 벗어나거나 NaN이면 오류로 기록한다.
    pub fn set_col_width(&mut self, col: u32, chars: f64) {
        if !self.check_pos(0, col, "열 폭") {
            return;
        }
        if !(0.0..=MAX_COL_WIDTH).contains(&chars) {
            let msg = format!(
                "시트 '{}'의 {}열: 열 폭 {chars}는 쓸 수 없습니다. 0~{MAX_COL_WIDTH} 글자여야 합니다.",
                self.name,
                col_name(col)
            );
            self.record(XlsxError::BadParam(msg));
            return;
        }
        self.col_widths.insert(col, chars);
    }

    /// 위에서 `rows`행을 고정한다(스크롤해도 보인다). 0이면 고정을 푼다.
    pub fn freeze_rows(&mut self, rows: u32) {
        if rows >= MAX_ROWS {
            let msg = format!(
                "시트 '{}': 고정할 행 수 {rows}가 Excel 한계를 넘습니다. {}행 이하여야 합니다.",
                self.name,
                MAX_ROWS - 1
            );
            self.record(XlsxError::OutOfRange(msg));
            return;
        }
        self.freeze = rows;
    }

    fn range(&mut self, r0: u32, c0: u32, r1: u32, c1: u32, what: &str) -> Option<Range> {
        let range = Range {
            r0: r0.min(r1),
            c0: c0.min(c1),
            r1: r0.max(r1),
            c1: c0.max(c1),
        };
        if self.check_pos(range.r1, range.c1, what) {
            Some(range)
        } else {
            None
        }
    }

    /// `(r0, c0)`부터 `(r1, c1)`까지(양 끝 포함) 칸을 하나로 합친다. 값은 왼쪽 위 칸의 것이 보인다.
    ///
    /// 양 끝 순서는 바뀌어도 된다. 한 칸짜리 범위는 무시한다. 이미 합친 범위와 겹치면 오류로 기록한다
    /// (Excel이 파일을 고치겠다고 묻게 되기 때문이다).
    pub fn merge(&mut self, r0: u32, c0: u32, r1: u32, c1: u32) {
        let Some(range) = self.range(r0, c0, r1, c1, "병합 범위") else {
            return;
        };
        if range.r0 == range.r1 && range.c0 == range.c1 {
            return;
        }
        if let Some(old) = self.merges.iter().find(|m| m.overlaps(&range)) {
            let msg = format!(
                "시트 '{}': 병합 범위 {}가 이미 합친 범위 {}와 겹칩니다.",
                self.name,
                xml::range_ref(&range),
                xml::range_ref(old)
            );
            self.record(XlsxError::BadParam(msg));
            return;
        }
        self.merges.push(range);
    }

    /// 자동 필터를 건다. 첫 행(`r0`)이 머리글이 된다. 시트마다 하나이며 다시 부르면 바뀐다.
    pub fn autofilter(&mut self, r0: u32, c0: u32, r1: u32, c1: u32) {
        if let Some(range) = self.range(r0, c0, r1, c1, "자동 필터 범위") {
            self.autofilter = Some(range);
        }
    }
}

// ---------------------------------------------------------------------------
// 통합 문서
// ---------------------------------------------------------------------------

/// 통합 문서(xlsx 파일 하나).
#[derive(Debug, Clone, Default)]
pub struct Workbook {
    sheets: Vec<Sheet>,
    title: String,
    author: String,
    created: Option<String>,
}

impl Workbook {
    /// 빈 통합 문서.
    pub fn new() -> Workbook {
        Workbook::default()
    }

    /// 문서 속성의 제목과 작성자를 정한다. 빈 문자열이면 적지 않는다.
    /// XML에 쓸 수 없는 제어 문자는 지운다.
    pub fn set_properties(&mut self, title: &str, author: &str) {
        self.title = title.to_string();
        self.author = author.to_string();
    }

    /// 문서 속성의 만든 시각을 정한다. `YYYY-MM-DDTHH:MM:SSZ`(UTC) 꼴만 받는다.
    ///
    /// 부르지 않으면 만든 시각을 적지 않는다(같은 내용이면 같은 파일). 이 crate는 현재 시각을 읽지 않는다.
    pub fn set_created(&mut self, iso_utc: &str) -> Result<(), XlsxError> {
        if !xml::is_w3cdtf_utc(iso_utc) {
            return Err(XlsxError::BadParam(format!(
                "만든 시각 '{iso_utc}'의 꼴이 맞지 않습니다. 2026-11-27T09:30:00Z처럼 UTC로 적어야 합니다."
            )));
        }
        self.created = Some(iso_utc.to_string());
        Ok(())
    }

    /// 시트를 덧붙이고 그 번호(0부터)를 돌려준다.
    ///
    /// 이름은 1~31자(UTF-16 단위), `\ / ? * [ ] :`와 제어 문자 금지, 작은따옴표로 시작하거나 끝나면 안 되고,
    /// `History`(Excel 예약어)와 이미 있는 이름(대소문자 무시)은 쓸 수 없다.
    pub fn add_sheet(&mut self, name: &str) -> Result<usize, XlsxError> {
        check_sheet_name(name)?;
        let lower = name.to_lowercase();
        if self.sheets.iter().any(|s| s.name.to_lowercase() == lower) {
            return Err(XlsxError::SheetName(format!(
                "시트 이름 '{name}'이(가) 이미 있습니다. Excel은 대소문자를 가리지 않으므로 다른 이름을 쓰세요."
            )));
        }
        if self.sheets.len() >= MAX_SHEETS {
            return Err(XlsxError::BadParam(format!(
                "시트가 너무 많습니다. 한 파일에 {MAX_SHEETS}개까지 넣을 수 있습니다."
            )));
        }
        self.sheets.push(Sheet::new(name.to_string()));
        Ok(self.sheets.len() - 1)
    }

    /// 시트 수.
    pub fn sheet_count(&self) -> usize {
        self.sheets.len()
    }

    /// 시트를 읽기 전용으로 꺼낸다.
    pub fn sheet(&self, index: usize) -> Option<&Sheet> {
        self.sheets.get(index)
    }

    /// 시트를 고치려고 꺼낸다.
    pub fn sheet_mut(&mut self, index: usize) -> Option<&mut Sheet> {
        self.sheets.get_mut(index)
    }

    /// 이름으로 시트 번호를 찾는다(대소문자 무시).
    pub fn sheet_index(&self, name: &str) -> Option<usize> {
        let lower = name.to_lowercase();
        self.sheets
            .iter()
            .position(|s| s.name.to_lowercase() == lower)
    }

    /// xlsx 파일의 바이트를 만든다.
    ///
    /// 시트가 없거나 시트에 기록된 문제가 있으면 첫 문제를 오류로 돌려준다(시트 순서대로 본다).
    pub fn to_bytes(&self) -> Result<Vec<u8>, XlsxError> {
        write::workbook_bytes(self)
    }
}

/// 시트 이름 규칙을 확인한다.
fn check_sheet_name(name: &str) -> Result<(), XlsxError> {
    let bad = |why: &str| {
        Err(XlsxError::SheetName(format!(
            "시트 이름 '{}'을(를) 쓸 수 없습니다: {why}",
            xml::printable(name)
        )))
    };
    if name.trim().is_empty() {
        return bad("이름이 비어 있습니다.");
    }
    let len = name.encode_utf16().count();
    if len > MAX_SHEET_NAME_LEN {
        return bad(&format!(
            "{len}자입니다. {MAX_SHEET_NAME_LEN}자 이하여야 합니다."
        ));
    }
    if let Some(c) = name
        .chars()
        .find(|c| matches!(c, '\\' | '/' | '?' | '*' | '[' | ']' | ':'))
    {
        return bad(&format!(
            "'{c}' 글자가 들어 있습니다. \\ / ? * [ ] : 는 쓸 수 없습니다."
        ));
    }
    if name.chars().any(xml::is_forbidden_char) {
        return bad("제어 문자가 들어 있습니다.");
    }
    if name.starts_with('\'') || name.ends_with('\'') {
        return bad("작은따옴표(')로 시작하거나 끝날 수 없습니다.");
    }
    if name.eq_ignore_ascii_case("history") {
        return bad("History는 Excel이 쓰는 이름입니다.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sheet_name_rules() {
        let mut wb = Workbook::new();
        assert_eq!(wb.add_sheet("조건 요약"), Ok(0));
        assert!(matches!(wb.add_sheet(""), Err(XlsxError::SheetName(_))));
        assert!(matches!(wb.add_sheet("   "), Err(XlsxError::SheetName(_))));
        for bad in [
            "a/b", "a\\b", "a?", "a*", "[a", "a]", "a:b", "'a", "a'", "History", "HISTORY",
            "a\u{1}",
        ] {
            assert!(
                matches!(wb.add_sheet(bad), Err(XlsxError::SheetName(_))),
                "{bad:?}"
            );
        }
        assert!(wb.add_sheet(&"가".repeat(31)).is_ok());
        assert!(wb.add_sheet(&"가".repeat(32)).is_err());
        // 이모지는 UTF-16 두 단위다: 15개 + 1자 = 31단위는 되고, 16개 = 32단위는 안 된다.
        assert!(wb.add_sheet(&format!("{}a", "😀".repeat(15))).is_ok());
        assert!(wb.add_sheet(&"😀".repeat(16)).is_err());
        assert!(wb.add_sheet("a'b").is_ok());
        // 대소문자 무시 중복
        assert!(wb.add_sheet("Data").is_ok());
        assert!(matches!(wb.add_sheet("DATA"), Err(XlsxError::SheetName(_))));
        assert!(matches!(
            wb.add_sheet("조건 요약"),
            Err(XlsxError::SheetName(_))
        ));
        assert_eq!(wb.sheet_index("data"), Some(wb.sheet_count() - 1));
    }

    #[test]
    fn set_replaces_and_clears() {
        let mut wb = Workbook::new();
        let i = wb.add_sheet("s").unwrap();
        let s = wb.sheet_mut(i).unwrap();
        s.set(3, 2, Cell::int(5));
        s.set(3, 0, Cell::text("a"));
        s.set(3, 2, Cell::text("b"));
        assert_eq!(s.get(3, 2), Some(&Cell::text("b")));
        assert_eq!(s.next_row(), 4);
        s.set(3, 2, Cell::empty());
        assert_eq!(s.get(3, 2), None);
        s.set(3, 0, Cell::empty());
        assert!(s.rows.is_empty());
        assert_eq!(s.append_row(vec![Cell::text("x")]), 4);
        assert_eq!(s.append_row(vec![]), 5);
        assert_eq!(s.next_row(), 6);
        assert!(s.error().is_none());
    }

    #[test]
    fn problems_are_recorded_once() {
        let mut wb = Workbook::new();
        let i = wb.add_sheet("s").unwrap();
        let s = wb.sheet_mut(i).unwrap();
        s.set(0, 0, Cell::number(f64::NAN));
        s.set(MAX_ROWS, 0, Cell::int(1));
        assert!(matches!(s.error(), Some(XlsxError::BadNumber(m)) if m.contains("A1")));
        assert_eq!(s.get(0, 0), None);
        assert!(matches!(wb.to_bytes(), Err(XlsxError::BadNumber(_))));
    }

    #[test]
    fn merge_overlap_is_error() {
        let mut wb = Workbook::new();
        let i = wb.add_sheet("s").unwrap();
        let s = wb.sheet_mut(i).unwrap();
        s.merge(0, 0, 0, 3);
        s.merge(1, 1, 1, 1); // 한 칸: 무시
        s.merge(2, 2, 1, 0); // 뒤집힌 순서
        assert!(s.error().is_none());
        assert_eq!(s.merges.len(), 2);
        s.merge(0, 3, 2, 4);
        assert!(matches!(s.error(), Some(XlsxError::BadParam(m)) if m.contains("A1:D1")));
    }
}
