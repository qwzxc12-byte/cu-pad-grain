//! 잘못된 입력은 panic 없이 오류가 된다.

use pg_xlsx::{Cell, MAX_COLS, MAX_ROWS, Workbook, XlsxError};

fn one_sheet() -> Workbook {
    let mut wb = Workbook::new();
    wb.add_sheet("s").unwrap();
    wb
}

fn err_of(f: impl FnOnce(&mut pg_xlsx::Sheet)) -> XlsxError {
    let mut wb = one_sheet();
    f(wb.sheet_mut(0).unwrap());
    let from_sheet = wb.sheet(0).unwrap().error().cloned();
    let err = wb.to_bytes().expect_err("오류여야 한다");
    assert_eq!(
        from_sheet.as_ref(),
        Some(&err),
        "Sheet::error와 to_bytes의 오류가 같아야 한다"
    );
    // 문장은 한국어로 비어 있지 않다.
    assert!(!err.to_string().is_empty());
    err
}

#[test]
fn no_sheets() {
    assert_eq!(Workbook::new().to_bytes(), Err(XlsxError::NoSheets));
    assert!(XlsxError::NoSheets.to_string().contains("시트"));
}

#[test]
fn nan_and_infinity_are_errors() {
    for v in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let e = err_of(|s| s.set(2, 1, Cell::number(v)));
        assert!(
            matches!(&e, XlsxError::BadNumber(m) if m.contains("B3") && m.contains("'s'")),
            "{e}"
        );
        let e = err_of(|s| {
            s.append_row(vec![Cell::int(1), Cell::number(v)]);
        });
        assert!(
            matches!(&e, XlsxError::BadNumber(m) if m.contains("B1")),
            "{e}"
        );
    }
}

#[test]
fn out_of_range_positions() {
    type Case = Box<dyn Fn(&mut pg_xlsx::Sheet)>;
    let cases: Vec<Case> = vec![
        Box::new(|s| s.set(MAX_ROWS, 0, Cell::int(1))),
        Box::new(|s| s.set(0, MAX_COLS, Cell::int(1))),
        Box::new(|s| s.set(u32::MAX, u32::MAX, Cell::int(1))),
        Box::new(|s| s.set_col_width(MAX_COLS, 5.0)),
        Box::new(|s| s.merge(0, 0, MAX_ROWS, 1)),
        Box::new(|s| s.autofilter(0, 0, 1, MAX_COLS)),
        Box::new(|s| s.freeze_rows(MAX_ROWS)),
        Box::new(|s| {
            s.append_row(vec![Cell::int(0); MAX_COLS as usize + 1]);
        }),
        Box::new(|s| {
            s.set(MAX_ROWS - 1, 0, Cell::int(1));
            s.append_row(vec![Cell::int(2)]);
        }),
    ];
    for (i, f) in cases.into_iter().enumerate() {
        let e = err_of(f);
        assert!(matches!(e, XlsxError::OutOfRange(_)), "{i}: {e}");
    }
}

#[test]
fn append_row_fills_up_to_the_last_row() {
    let mut wb = one_sheet();
    let s = wb.sheet_mut(0).unwrap();
    s.set(MAX_ROWS - 2, 0, Cell::int(1));
    assert_eq!(s.append_row(vec![Cell::int(2)]), MAX_ROWS - 1);
    assert!(s.error().is_none());
    // 다음 행은 없다.
    assert_eq!(s.append_row(vec![Cell::int(3)]), MAX_ROWS);
    assert!(matches!(s.error(), Some(XlsxError::OutOfRange(_))));
}

#[test]
fn full_width_row_is_allowed() {
    let mut wb = one_sheet();
    let s = wb.sheet_mut(0).unwrap();
    s.append_row(vec![Cell::int(7); MAX_COLS as usize]);
    assert!(s.error().is_none());
    assert!(wb.to_bytes().is_ok());
}

#[test]
fn text_length_limit_counts_utf16_units() {
    let ok = [
        "a".repeat(32_767),
        "가".repeat(32_767),
        format!("{}😀", "a".repeat(32_765)),
    ];
    for t in ok {
        let mut wb = one_sheet();
        wb.sheet_mut(0).unwrap().set(0, 0, Cell::text(t));
        assert!(wb.to_bytes().is_ok());
    }
    let bad = [
        "a".repeat(32_768),
        "가".repeat(32_768),
        format!("{}😀", "a".repeat(32_766)),
        "😀".repeat(16_384),
    ];
    for t in bad {
        let e = err_of(|s| s.set(0, 0, Cell::text(t)));
        assert!(
            matches!(&e, XlsxError::TextTooLong(m) if m.contains("A1")),
            "{e}"
        );
    }
}

#[test]
fn bad_column_width() {
    for w in [-0.5, 255.01, f64::NAN, f64::INFINITY] {
        let e = err_of(|s| s.set_col_width(2, w));
        assert!(
            matches!(&e, XlsxError::BadParam(m) if m.contains("C열")),
            "{e}"
        );
    }
}

#[test]
fn overlapping_merges() {
    let e = err_of(|s| {
        s.merge(0, 0, 2, 2);
        s.merge(2, 2, 3, 3);
    });
    assert!(
        matches!(&e, XlsxError::BadParam(m) if m.contains("C3:D4") && m.contains("A1:C3")),
        "{e}"
    );
    // 맞닿기만 하면 괜찮다.
    let mut wb = one_sheet();
    let s = wb.sheet_mut(0).unwrap();
    s.merge(0, 0, 2, 2);
    s.merge(3, 0, 3, 2);
    s.merge(0, 3, 3, 3);
    assert!(s.error().is_none());
}

#[test]
fn first_problem_wins_and_other_sheets_are_checked() {
    let mut wb = Workbook::new();
    wb.add_sheet("좋음").unwrap();
    wb.add_sheet("나쁨").unwrap();
    let s = wb.sheet_mut(1).unwrap();
    s.set(0, 0, Cell::number(f64::NAN));
    s.set_col_width(0, -1.0);
    let e = wb.to_bytes().unwrap_err();
    assert!(
        matches!(&e, XlsxError::BadNumber(m) if m.contains("'나쁨'")),
        "{e}"
    );
}

#[test]
fn created_must_be_utc_w3cdtf() {
    let mut wb = one_sheet();
    for bad in [
        "",
        "2026-11-27",
        "2026-11-27T09:30:00",
        "2026-11-27T09:30:00+09:00",
        "2026-02-30T00:00:00Z",
        "<script>",
    ] {
        assert!(
            matches!(wb.set_created(bad), Err(XlsxError::BadParam(_))),
            "{bad}"
        );
    }
    assert!(wb.set_created("2026-11-27T00:00:00Z").is_ok());
}

#[test]
fn sheet_name_errors_do_not_add_sheets() {
    let mut wb = Workbook::new();
    for bad in ["", "a:b", "x".repeat(32).as_str(), "History", "'q"] {
        assert!(
            matches!(wb.add_sheet(bad), Err(XlsxError::SheetName(_))),
            "{bad}"
        );
    }
    assert_eq!(wb.sheet_count(), 0);
    assert!(wb.sheet_mut(0).is_none());
}
