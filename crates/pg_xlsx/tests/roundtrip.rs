//! 만든 xlsx를 pg_codec inflate와 시험용 ZIP·XML 읽기로 되읽어 구조와 칸 값을 확인한다.

mod common;

use common::{Val, read_book};
use pg_xlsx::{Cell, NumFmt, Workbook};

const HEADER_FILL: &str = "FFDDEBF7";
const WARN_FILL: &str = "FFFCE4D6";

fn tricky_strings() -> Vec<String> {
    vec![
        "=SUM(A1:A2)".into(),
        "=1+1".into(),
        "+1".into(),
        "-1".into(),
        "@SUM(1)".into(),
        "  앞뒤 공백  ".into(),
        "\t탭".into(),
        "끝 줄바꿈\n".into(),
        "줄\n바꿈".into(),
        "CR\r\nLF\r".into(),
        "제어\u{0}\u{1}\u{8}\u{B}\u{C}\u{E}\u{1F}문자".into(),
        "_x0041_".into(),
        "_x005F_".into(),
        "a_x00e9_b _xZZZZ_ _x12_".into(),
        "😀👍🏽 이모지".into(),
        "<b>&amp;\"'</b> ]]>".into(),
        "\u{FFFE}\u{FFFF}\u{FFFD}".into(),
        "가".repeat(32_767),
        format!("{}😀", "a".repeat(32_765)),
        String::new(),
        " ".into(),
    ]
}

#[test]
fn package_structure() {
    let mut wb = Workbook::new();
    wb.set_properties("제목 <&>", "작성자\u{1}");
    wb.set_created("2026-11-27T09:30:00Z").unwrap();
    wb.add_sheet("첫 시트").unwrap();
    let i = wb.add_sheet("둘째 'a' & b").unwrap();
    wb.sheet_mut(i).unwrap().set(0, 0, Cell::text("x"));
    let bytes = wb.to_bytes().unwrap();
    let book = read_book(&bytes);
    let names: Vec<&str> = book.parts.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        names,
        [
            "[Content_Types].xml",
            "_rels/.rels",
            "docProps/core.xml",
            "docProps/app.xml",
            "xl/workbook.xml",
            "xl/_rels/workbook.xml.rels",
            "xl/worksheets/sheet1.xml",
            "xl/worksheets/sheet2.xml",
            "xl/styles.xml",
            "xl/sharedStrings.xml",
        ]
    );
    assert_eq!(book.sheets[0].name, "첫 시트");
    assert_eq!(book.sheets[1].name, "둘째 'a' & b");
    assert_eq!(book.title.as_deref(), Some("제목 <&>"));
    // 제어 문자는 문서 속성에서 지운다.
    assert_eq!(book.creator.as_deref(), Some("작성자"));
    assert_eq!(book.created.as_deref(), Some("2026-11-27T09:30:00Z"));
    // 빈 시트
    assert_eq!(book.sheets[0].dimension, "A1");
    assert!(book.sheets[0].cells.is_empty());
    // 첫 시트만 선택 상태
    let selected: Vec<Option<&str>> = book
        .sheets
        .iter()
        .map(|s| {
            s.xml
                .kid("sheetViews")
                .unwrap()
                .kid("sheetView")
                .unwrap()
                .attr("tabSelected")
        })
        .collect();
    assert_eq!(selected, [Some("1"), None]);
}

#[test]
fn no_strings_no_shared_strings_part_and_no_created() {
    let mut wb = Workbook::new();
    let i = wb.add_sheet("n").unwrap();
    wb.sheet_mut(i).unwrap().set(0, 0, Cell::number(1.0));
    let book = read_book(&wb.to_bytes().unwrap());
    assert!(book.part("xl/sharedStrings.xml").is_none());
    assert!(book.created.is_none());
    assert!(book.title.is_none());
    let core = String::from_utf8(book.part("docProps/core.xml").unwrap().to_vec()).unwrap();
    assert!(!core.contains("created") && !core.contains("modified"));
}

#[test]
fn text_values_round_trip() {
    let mut wb = Workbook::new();
    let i = wb.add_sheet("문자열").unwrap();
    let s = wb.sheet_mut(i).unwrap();
    let list = tricky_strings();
    for t in &list {
        s.append_row(vec![Cell::text(t.clone())]);
    }
    assert!(s.error().is_none(), "{:?}", s.error());
    let book = read_book(&wb.to_bytes().unwrap());
    let sh = book.sheet("문자열");
    for (r, t) in list.iter().enumerate() {
        let (v, _) = &sh.cells[&(r as u32, 0)];
        assert_eq!(v, &Val::Text(t.clone()), "{r}행");
    }
    // 문자열 칸은 모두 t="s"이고 수식은 없다(read_book이 <f>를 확인한다).
    let raw = String::from_utf8(book.part("xl/worksheets/sheet1.xml").unwrap().to_vec()).unwrap();
    assert!(!raw.contains("<f>") && !raw.contains("<f "));
    assert_eq!(raw.matches("t=\"s\"").count(), list.len());
}

#[test]
fn shared_strings_are_deduplicated_in_first_use_order() {
    let mut wb = Workbook::new();
    let a = wb.add_sheet("a").unwrap();
    let b = wb.add_sheet("b").unwrap();
    wb.sheet_mut(b).unwrap().set(0, 0, Cell::text("둘"));
    let s = wb.sheet_mut(a).unwrap();
    s.set(1, 0, Cell::text("셋"));
    s.set(0, 1, Cell::text("둘"));
    s.set(0, 0, Cell::text("하나"));
    s.set(1, 1, Cell::text("하나"));
    let book = read_book(&wb.to_bytes().unwrap());
    let sst = common::parse_xml(book.part("xl/sharedStrings.xml").unwrap());
    let list: Vec<String> = sst.kids("si").iter().map(|e| e.text()).collect();
    assert_eq!(list, ["하나", "둘", "셋"]);
    assert_eq!(sst.attr("count"), Some("5"));
    assert_eq!(sst.attr("uniqueCount"), Some("3"));
}

#[test]
fn number_and_bool_values_round_trip() {
    let nums = [
        0.0,
        -0.0,
        0.1,
        1.0 / 3.0,
        -2.5,
        1e300,
        -1e-300,
        f64::MAX,
        f64::MIN_POSITIVE,
        123_456_789_012_345.0,
        9_007_199_254_740_992.0,
        1e-5,
        9.999_999_999_999_998e15,
        1e16,
        std::f64::consts::E,
    ];
    let mut wb = Workbook::new();
    let i = wb.add_sheet("숫자").unwrap();
    let s = wb.sheet_mut(i).unwrap();
    for v in nums {
        s.append_row(vec![Cell::number(v)]);
    }
    s.append_row(vec![
        Cell::int(-42),
        Cell::int(i64::MAX),
        Cell::boolean(true),
        Cell::boolean(false),
    ]);
    let book = read_book(&wb.to_bytes().unwrap());
    let sh = book.sheet("숫자");
    for (r, v) in nums.iter().enumerate() {
        let Val::Num(got) = sh.cells[&(r as u32, 0)].0 else {
            panic!("{r}행이 숫자가 아니다");
        };
        // -0은 0으로 적는다. 그 밖에는 비트까지 같아야 한다.
        let want = if *v == 0.0 { 0.0 } else { *v };
        assert_eq!(got.to_bits(), want.to_bits(), "{v}");
    }
    let r = nums.len() as u32;
    assert_eq!(sh.cells[&(r, 0)].0, Val::Num(-42.0));
    assert_eq!(sh.cells[&(r, 1)].0, Val::Num(i64::MAX as f64));
    assert_eq!(sh.cells[&(r, 2)].0, Val::Bool(true));
    assert_eq!(sh.cells[&(r, 3)].0, Val::Bool(false));
}

#[test]
fn styles_and_formats() {
    let mut wb = Workbook::new();
    let i = wb.add_sheet("꾸밈").unwrap();
    let s = wb.sheet_mut(i).unwrap();
    let cells = vec![
        Cell::text("머리").header(),
        Cell::text("주의").warn(),
        Cell::text("둘 다").header().warn(),
        Cell::text("굵게").bold(),
        Cell::text("줄\n바꿈").wrap(),
        Cell::text("오른쪽").align_right(),
        Cell::number(1.0).fmt(NumFmt::Fixed(0)),
        Cell::number(1.0).fmt(NumFmt::Fixed(2)),
        Cell::number(1.0).fmt(NumFmt::Fixed(3)),
        Cell::number(1.0).fmt(NumFmt::Fixed(200)),
        Cell::number(0.5).fmt(NumFmt::Percent(0)),
        Cell::number(0.5).fmt(NumFmt::Percent(1)),
        Cell::number(0.5).fmt(NumFmt::Percent(2)),
        Cell::number(1e6).fmt(NumFmt::Thousands),
        Cell::empty().header(),
        Cell::number(2.0),
        Cell::number(3.0)
            .fmt(NumFmt::Fixed(3))
            .wrap()
            .align_right()
            .bold(),
    ];
    s.append_row(cells);
    let book = read_book(&wb.to_bytes().unwrap());
    let sh = book.sheet("꾸밈");
    let xf = |c: u32| sh.cells[&(0, c)].1.clone();

    let h = xf(0);
    assert!(h.bold);
    assert_eq!(h.fill.as_deref(), Some(HEADER_FILL));
    assert_eq!(h.bottom_border.as_deref(), Some("thin"));
    let w = xf(1);
    assert!(!w.bold);
    assert_eq!(w.fill.as_deref(), Some(WARN_FILL));
    assert_eq!(w.bottom_border, None);
    let hw = xf(2);
    assert!(hw.bold);
    assert_eq!(hw.fill.as_deref(), Some(WARN_FILL));
    assert_eq!(hw.bottom_border.as_deref(), Some("thin"));
    assert!(xf(3).bold && xf(3).fill.is_none());
    assert!(xf(4).wrap);
    assert_eq!(xf(5).horizontal.as_deref(), Some("right"));
    let fmts: Vec<String> = (6..14).map(|c| xf(c).num_fmt).collect();
    assert_eq!(
        fmts,
        [
            "0".to_string(),
            "0.00".into(),
            "0.000".into(),
            format!("0.{}", "0".repeat(30)),
            "0%".into(),
            "0.0%".into(),
            "0.00%".into(),
            "#,##0".into(),
        ]
    );
    // 꾸밈만 있는 빈 칸도 적힌다.
    assert_eq!(sh.cells[&(0, 14)].0, Val::Empty);
    assert!(xf(14).bold);
    assert_eq!(
        xf(15),
        common::XfInfo {
            num_fmt: "General".into(),
            ..Default::default()
        }
    );
    let all = xf(16);
    assert!(all.bold && all.wrap);
    assert_eq!(all.horizontal.as_deref(), Some("right"));
    assert_eq!(all.num_fmt, "0.000");
    // 같은 꾸밈은 xf 하나를 같이 쓴다.
    let raw = String::from_utf8(book.part("xl/worksheets/sheet1.xml").unwrap().to_vec()).unwrap();
    let st = common::parse_xml(book.part("xl/styles.xml").unwrap());
    let n_xf = st.kid("cellXfs").unwrap().kids("xf").len();
    assert_eq!(
        n_xf, 16,
        "기본 1 + 서로 다른 꾸밈 15(꾸밈만 있는 빈 머리글 칸은 머리글과 같은 xf)"
    );
    assert!(
        raw.contains("<c r=\"P1\"><v>2</v></c>"),
        "기본 꾸밈 칸에는 s를 적지 않는다"
    );
}

#[test]
fn layout_widths_freeze_merge_filter() {
    let mut wb = Workbook::new();
    wb.add_sheet("앞").unwrap();
    let i = wb.add_sheet("조건's 요약").unwrap();
    let s = wb.sheet_mut(i).unwrap();
    s.set_col_width(0, 10.0);
    s.set_col_width(3, 0.0);
    s.set_col_width(16_383, 255.0);
    s.freeze_rows(2);
    s.merge(5, 4, 3, 2); // 뒤집힌 순서 -> C4:E6
    s.merge(0, 0, 0, 3);
    s.autofilter(1, 0, 9, 3);
    s.set(9, 3, Cell::int(1));
    let book = read_book(&wb.to_bytes().unwrap());
    let sh = book.sheet("조건's 요약");
    assert_eq!(
        sh.widths[&0],
        ((10.0f64 * 7.0 + 5.0) / 7.0 * 256.0).trunc() / 256.0
    );
    assert_eq!(sh.widths[&3], (5.0f64 / 7.0 * 256.0).trunc() / 256.0);
    assert_eq!(
        sh.widths[&16_383],
        ((255.0f64 * 7.0 + 5.0) / 7.0 * 256.0).trunc() / 256.0
    );
    assert_eq!(sh.freeze, Some((2, "A3".to_string())));
    assert_eq!(sh.merges, ["A1:D1", "C4:E6"], "병합은 정렬해 적는다");
    assert_eq!(sh.autofilter.as_deref(), Some("A2:D10"));
    assert_eq!(sh.dimension, "D10");
    assert_eq!(
        book.defined_names,
        [(
            "_xlnm._FilterDatabase".to_string(),
            "1".to_string(),
            "'조건''s 요약'!$A$2:$D$10".to_string()
        )]
    );
    // 고정 없음
    assert_eq!(book.sheet("앞").freeze, None);
}

#[test]
fn freeze_zero_removes_pane() {
    let mut wb = Workbook::new();
    let i = wb.add_sheet("s").unwrap();
    let s = wb.sheet_mut(i).unwrap();
    s.freeze_rows(3);
    s.freeze_rows(0);
    let book = read_book(&wb.to_bytes().unwrap());
    assert_eq!(book.sheet("s").freeze, None);
}

/// 같은 내용을 다른 순서로 넣어도 바이트까지 같다.
#[test]
fn deterministic_regardless_of_insertion_order() {
    let make = |reverse: bool| {
        let mut wb = Workbook::new();
        wb.set_properties("t", "a");
        let i = wb.add_sheet("s").unwrap();
        let s = wb.sheet_mut(i).unwrap();
        let mut items: Vec<(u32, u32, Cell)> = Vec::new();
        for r in 0..50u32 {
            for c in 0..7u32 {
                let cell = match (r + c) % 4 {
                    0 => Cell::text(format!("글 {}", (r * c) % 11)).warn(),
                    1 => Cell::number(f64::from(r) / f64::from(c + 1))
                        .fmt(NumFmt::Fixed((c % 4) as u8)),
                    2 => Cell::boolean(r % 2 == 0).header(),
                    _ => Cell::int(i64::from(r * 1000 + c)).fmt(NumFmt::Percent(c as u8)),
                };
                items.push((r, c, cell));
            }
        }
        let mut merges = vec![(60u32, 0u32, 60u32, 3u32), (61, 0, 62, 1), (70, 5, 71, 6)];
        let mut widths = vec![(0u32, 12.5), (4, 8.0), (6, 30.0)];
        if reverse {
            items.reverse();
            merges.reverse();
            widths.reverse();
        }
        for (r, c, cell) in items {
            s.set(r, c, cell);
        }
        for (r0, c0, r1, c1) in merges {
            s.merge(r0, c0, r1, c1);
        }
        for (c, w) in widths {
            s.set_col_width(c, w);
        }
        s.freeze_rows(1);
        s.autofilter(0, 0, 49, 6);
        wb.to_bytes().unwrap()
    };
    let a = make(false);
    let b = make(false);
    let c = make(true);
    assert_eq!(a, b, "같은 입력 두 번");
    assert_eq!(a, c, "넣은 순서만 다름");
    read_book(&a);
}

#[test]
fn overwritten_cells_leave_no_trace() {
    let make = |extra: bool| {
        let mut wb = Workbook::new();
        let i = wb.add_sheet("s").unwrap();
        let s = wb.sheet_mut(i).unwrap();
        if extra {
            s.set(0, 0, Cell::text("지워질 글").header());
            s.set(5, 5, Cell::number(1.0));
            s.set(5, 5, Cell::empty());
        }
        s.set(0, 0, Cell::text("남는 글"));
        wb.to_bytes().unwrap()
    };
    // 덮어쓴 칸의 문자열·꾸밈은 공유 문자열 표와 꾸밈 표에 남지 않는다.
    assert_eq!(make(true), make(false));
}

#[test]
fn big_sheet_100k_rows_by_10_cols() {
    let rows = 100_000u32;
    let t0 = std::time::Instant::now();
    let mut wb = Workbook::new();
    let i = wb.add_sheet("grain별 ECD").unwrap();
    let s = wb.sheet_mut(i).unwrap();
    s.append_row(
        (0..10)
            .map(|c| Cell::text(format!("열 {c}")).header())
            .collect(),
    );
    s.freeze_rows(1);
    for r in 0..rows {
        let mut cells = Vec::with_capacity(10);
        cells.push(Cell::text(format!("조건 {}", r % 13)));
        cells.push(Cell::text(format!("die_{:05}.tif", r / 50)));
        for c in 0..8u32 {
            cells.push(Cell::number(f64::from(r) * 0.25 + f64::from(c)).fmt(NumFmt::Fixed(3)));
        }
        s.append_row(cells);
    }
    s.autofilter(0, 0, rows, 9);
    let bytes = wb.to_bytes().unwrap();
    let secs = t0.elapsed().as_secs_f64();
    println!("100000행 x 10열: {secs:.3}초, {} 바이트", bytes.len());
    // 크기: 칸당 수 바이트 수준이어야 한다.
    assert!(bytes.len() < 20_000_000, "{} 바이트", bytes.len());
    if !cfg!(debug_assertions) {
        // 목표는 1초 안쪽이다. 시험 기계의 부하를 생각해 넉넉히 잡는다.
        assert!(secs < 3.0, "{secs}초");
    }
    let book = read_book(&bytes);
    let sh = book.sheet("grain별 ECD");
    assert_eq!(sh.cells.len(), 10 * (rows as usize + 1));
    assert_eq!(sh.dimension, "A1:J100001");
    assert_eq!(sh.cells[&(100_000, 9)].0, Val::Num(99_999.0 * 0.25 + 7.0));
    assert_eq!(sh.cells[&(100_000, 1)].0, Val::Text("die_01999.tif".into()));
}

#[test]
fn extreme_positions() {
    let mut wb = Workbook::new();
    let i = wb.add_sheet("끝").unwrap();
    let s = wb.sheet_mut(i).unwrap();
    s.set(1_048_575, 16_383, Cell::text("마지막 칸"));
    s.set(0, 0, Cell::text("첫 칸"));
    s.merge(1_048_574, 16_382, 1_048_575, 16_383);
    s.freeze_rows(1_048_575);
    assert!(s.error().is_none());
    let book = read_book(&wb.to_bytes().unwrap());
    let sh = book.sheet("끝");
    assert_eq!(sh.dimension, "A1:XFD1048576");
    assert_eq!(
        sh.cells[&(1_048_575, 16_383)].0,
        Val::Text("마지막 칸".into())
    );
    assert_eq!(sh.merges, ["XFC1048575:XFD1048576"]);
    assert_eq!(sh.freeze, Some((1_048_575, "A1048576".into())));
}

#[test]
fn percent_point_format_shows_p_suffix() {
    // 비율 차이(%p) 칸: 값 0.026이 Excel에서 "2.6%p"로 보이게 `0.0%"p"` 형식을 쓴다.
    let mut wb = Workbook::new();
    let i = wb.add_sheet("퍼센트포인트").unwrap();
    let s = wb.sheet_mut(i).unwrap();
    s.append_row(vec![
        Cell::number(-0.026).fmt(NumFmt::PercentPoint(1)),
        Cell::number(0.1).fmt(NumFmt::PercentPoint(0)),
        Cell::number(0.1).fmt(NumFmt::PercentPoint(200)),
    ]);
    let book = read_book(&wb.to_bytes().unwrap());
    let sh = book.sheet("퍼센트포인트");
    assert_eq!(sh.cells[&(0, 0)].0, Val::Num(-0.026));
    assert_eq!(sh.cells[&(0, 0)].1.num_fmt, "0.0%\"p\"");
    assert_eq!(sh.cells[&(0, 1)].1.num_fmt, "0%\"p\"");
    assert_eq!(
        sh.cells[&(0, 2)].1.num_fmt,
        format!("0.{}%\"p\"", "0".repeat(30))
    );
}
