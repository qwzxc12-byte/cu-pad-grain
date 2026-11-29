//! 통합 문서를 SpreadsheetML 부품으로 적고 ZIP으로 묶는다.
//!
//! 순서가 결과를 정한다: 공유 문자열과 꾸밈 번호는 시트 순서, 행 순서, 열 순서로 처음 나온 차례대로 매긴다.
//! 칸은 행·열 순으로 정렬해 두므로 칸을 넣은 순서와 상관없이 같은 바이트가 나온다.
//! `HashMap`은 찾기에만 쓰고 순회하지 않는다.

use std::collections::HashMap;
use std::fmt::Write as _;

use pg_enc::deflate::Level;
use pg_enc::zip::{ZipMethod, ZipWriter};

use crate::xml::{
    excel_width, needs_preserve, push_abs_range, push_attr, push_cell_ref, push_cell_text,
    push_number, push_plain_text, range_ref,
};
use crate::{MAX_DECIMALS, NumFmt, Sheet, Style, Value, Workbook, XlsxError};

const XML_HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
const NS_MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const NS_REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const NS_PKG_REL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const FONT_NAME: &str = "맑은 고딕";
const HEADER_FILL: &str = "FFDDEBF7";
const WARN_FILL: &str = "FFFCE4D6";

fn zip_err(e: pg_enc::EncError) -> XlsxError {
    XlsxError::Zip(format!("Excel 파일을 ZIP으로 묶지 못했습니다: {e}"))
}

// ---------------------------------------------------------------------------
// 공유 문자열과 꾸밈 표
// ---------------------------------------------------------------------------

struct Strings<'a> {
    index: HashMap<&'a str, usize>,
    list: Vec<&'a str>,
    refs: u64,
}

impl<'a> Strings<'a> {
    fn new() -> Self {
        Strings {
            index: HashMap::new(),
            list: Vec::new(),
            refs: 0,
        }
    }

    fn id(&mut self, s: &'a str) -> usize {
        self.refs += 1;
        if let Some(&i) = self.index.get(s) {
            return i;
        }
        let i = self.list.len();
        self.list.push(s);
        self.index.insert(s, i);
        i
    }
}

/// 같은 xf가 되는 꾸밈을 하나로 맞춘다.
fn normalize(mut s: Style) -> Style {
    s.bold |= s.header;
    s.fmt = match s.fmt {
        NumFmt::Fixed(n) => NumFmt::Fixed(n.min(MAX_DECIMALS)),
        NumFmt::Percent(n) => NumFmt::Percent(n.min(MAX_DECIMALS)),
        NumFmt::PercentPoint(n) => NumFmt::PercentPoint(n.min(MAX_DECIMALS)),
        f => f,
    };
    s
}

struct Styles {
    index: HashMap<Style, usize>,
    /// 0번은 늘 기본 꾸밈이다.
    list: Vec<Style>,
}

impl Styles {
    fn new() -> Self {
        let mut index = HashMap::new();
        index.insert(Style::default(), 0);
        Styles {
            index,
            list: vec![Style::default()],
        }
    }

    fn id(&mut self, s: Style) -> usize {
        let s = normalize(s);
        if let Some(&i) = self.index.get(&s) {
            return i;
        }
        let i = self.list.len();
        self.list.push(s);
        self.index.insert(s, i);
        i
    }
}

/// 표시 형식의 Excel 내장 번호(있으면)와 형식 문자열.
fn num_fmt_code(fmt: NumFmt) -> (Option<u32>, String) {
    match fmt {
        NumFmt::General => (Some(0), "General".to_string()),
        NumFmt::Fixed(0) => (Some(1), "0".to_string()),
        NumFmt::Fixed(2) => (Some(2), "0.00".to_string()),
        NumFmt::Thousands => (Some(3), "#,##0".to_string()),
        NumFmt::Percent(0) => (Some(9), "0%".to_string()),
        NumFmt::Percent(2) => (Some(10), "0.00%".to_string()),
        NumFmt::Fixed(n) => (None, format!("0.{}", "0".repeat(usize::from(n)))),
        NumFmt::Percent(n) => (None, format!("0.{}%", "0".repeat(usize::from(n)))),
        NumFmt::PercentPoint(0) => (None, "0%\"p\"".to_string()),
        NumFmt::PercentPoint(n) => (None, format!("0.{}%\"p\"", "0".repeat(usize::from(n)))),
    }
}

// ---------------------------------------------------------------------------
// 통합 문서 전체
// ---------------------------------------------------------------------------

pub(crate) fn workbook_bytes(wb: &Workbook) -> Result<Vec<u8>, XlsxError> {
    if wb.sheets.is_empty() {
        return Err(XlsxError::NoSheets);
    }
    if let Some(err) = wb.sheets.iter().find_map(|s| s.error.clone()) {
        return Err(err);
    }
    let has_strings = wb.sheets.iter().any(|s| {
        s.rows
            .values()
            .flatten()
            .any(|(_, c)| matches!(c.value, Value::Text(_)))
    });

    let mut zip = ZipWriter::new();
    let add = |zip: &mut ZipWriter, name: &str, data: &str| {
        zip.add(name, data.as_bytes(), ZipMethod::Deflate)
            .map_err(zip_err)
    };
    add(
        &mut zip,
        "[Content_Types].xml",
        &content_types(wb, has_strings),
    )?;
    add(&mut zip, "_rels/.rels", &root_rels())?;
    add(&mut zip, "docProps/core.xml", &core_props(wb))?;
    add(&mut zip, "docProps/app.xml", &app_props())?;
    add(&mut zip, "xl/workbook.xml", &workbook_xml(wb))?;
    add(
        &mut zip,
        "xl/_rels/workbook.xml.rels",
        &workbook_rels(wb, has_strings),
    )?;

    // 시트는 하나씩 적어 바로 묶는다(큰 시트 여러 개의 XML을 한꺼번에 들고 있지 않도록).
    let mut strings = Strings::new();
    let mut styles = Styles::new();
    zip.set_level(Level::Fast);
    for (i, sheet) in wb.sheets.iter().enumerate() {
        let xml = sheet_xml(sheet, i == 0, &mut strings, &mut styles);
        add(&mut zip, &format!("xl/worksheets/sheet{}.xml", i + 1), &xml)?;
    }
    add(&mut zip, "xl/styles.xml", &styles_xml(&styles))?;
    if has_strings {
        add(
            &mut zip,
            "xl/sharedStrings.xml",
            &shared_strings_xml(&strings),
        )?;
    }
    zip.finish().map_err(zip_err)
}

fn content_types(wb: &Workbook, has_strings: bool) -> String {
    let mut x = String::from(XML_HEAD);
    x.push_str(
        "<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
         <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
         <Default Extension=\"xml\" ContentType=\"application/xml\"/>\
         <Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/>",
    );
    for i in 0..wb.sheets.len() {
        let _ = write!(
            x,
            "<Override PartName=\"/xl/worksheets/sheet{}.xml\" \
             ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>",
            i + 1
        );
    }
    x.push_str(
        "<Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/>",
    );
    if has_strings {
        x.push_str(
            "<Override PartName=\"/xl/sharedStrings.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml\"/>",
        );
    }
    x.push_str(
        "<Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/>\
         <Override PartName=\"/docProps/app.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.extended-properties+xml\"/>\
         </Types>",
    );
    x
}

fn root_rels() -> String {
    format!(
        "{XML_HEAD}<Relationships xmlns=\"{NS_PKG_REL}\">\
         <Relationship Id=\"rId1\" Type=\"{NS_REL}/officeDocument\" Target=\"xl/workbook.xml\"/>\
         <Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/>\
         <Relationship Id=\"rId3\" Type=\"{NS_REL}/extended-properties\" Target=\"docProps/app.xml\"/>\
         </Relationships>"
    )
}

fn core_props(wb: &Workbook) -> String {
    let mut x = String::from(XML_HEAD);
    x.push_str(
        "<cp:coreProperties \
         xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" \
         xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
         xmlns:dcterms=\"http://purl.org/dc/terms/\" \
         xmlns:dcmitype=\"http://purl.org/dc/dcmitype/\" \
         xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\">",
    );
    if !wb.title.is_empty() {
        x.push_str("<dc:title>");
        push_plain_text(&mut x, &wb.title);
        x.push_str("</dc:title>");
    }
    if !wb.author.is_empty() {
        x.push_str("<dc:creator>");
        push_plain_text(&mut x, &wb.author);
        x.push_str("</dc:creator>");
    }
    if let Some(created) = &wb.created {
        // set_created에서 꼴을 확인했으므로 이스케이프할 글자가 없다.
        let _ = write!(
            x,
            "<dcterms:created xsi:type=\"dcterms:W3CDTF\">{created}</dcterms:created>"
        );
    }
    x.push_str("</cp:coreProperties>");
    x
}

fn app_props() -> String {
    format!(
        "{XML_HEAD}<Properties xmlns=\"http://schemas.openxmlformats.org/officeDocument/2006/extended-properties\" \
         xmlns:vt=\"http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes\">\
         <Application>pg_xlsx</Application><DocSecurity>0</DocSecurity></Properties>"
    )
}

fn workbook_xml(wb: &Workbook) -> String {
    let mut x = String::from(XML_HEAD);
    let _ = write!(
        x,
        "<workbook xmlns=\"{NS_MAIN}\" xmlns:r=\"{NS_REL}\">\
         <bookViews><workbookView activeTab=\"0\"/></bookViews><sheets>"
    );
    for (i, sheet) in wb.sheets.iter().enumerate() {
        x.push_str("<sheet name=\"");
        push_attr(&mut x, &sheet.name);
        let _ = write!(x, "\" sheetId=\"{}\" r:id=\"rId{}\"/>", i + 1, i + 1);
    }
    x.push_str("</sheets>");
    let filters: Vec<(usize, &Sheet)> = wb
        .sheets
        .iter()
        .enumerate()
        .filter(|(_, s)| s.autofilter.is_some())
        .collect();
    if !filters.is_empty() {
        x.push_str("<definedNames>");
        for (i, sheet) in filters {
            if let Some(range) = &sheet.autofilter {
                let _ = write!(
                    x,
                    "<definedName name=\"_xlnm._FilterDatabase\" localSheetId=\"{i}\" hidden=\"1\">'"
                );
                push_plain_text(&mut x, &sheet.name.replace('\'', "''"));
                x.push_str("'!");
                push_abs_range(&mut x, range);
                x.push_str("</definedName>");
            }
        }
        x.push_str("</definedNames>");
    }
    x.push_str("</workbook>");
    x
}

fn workbook_rels(wb: &Workbook, has_strings: bool) -> String {
    let mut x = String::from(XML_HEAD);
    let _ = write!(x, "<Relationships xmlns=\"{NS_PKG_REL}\">");
    let n = wb.sheets.len();
    for i in 1..=n {
        let _ = write!(
            x,
            "<Relationship Id=\"rId{i}\" Type=\"{NS_REL}/worksheet\" Target=\"worksheets/sheet{i}.xml\"/>"
        );
    }
    let _ = write!(
        x,
        "<Relationship Id=\"rId{}\" Type=\"{NS_REL}/styles\" Target=\"styles.xml\"/>",
        n + 1
    );
    if has_strings {
        let _ = write!(
            x,
            "<Relationship Id=\"rId{}\" Type=\"{NS_REL}/sharedStrings\" Target=\"sharedStrings.xml\"/>",
            n + 2
        );
    }
    x.push_str("</Relationships>");
    x
}

// ---------------------------------------------------------------------------
// 시트
// ---------------------------------------------------------------------------

fn sheet_xml<'a>(
    sheet: &'a Sheet,
    first: bool,
    strings: &mut Strings<'a>,
    styles: &mut Styles,
) -> String {
    let cell_count: usize = sheet.rows.values().map(Vec::len).sum();
    let mut x = String::with_capacity(1024 + cell_count.saturating_mul(36));
    x.push_str(XML_HEAD);
    let _ = write!(x, "<worksheet xmlns=\"{NS_MAIN}\" xmlns:r=\"{NS_REL}\">");

    // 쓰인 칸을 모두 담는 범위
    x.push_str("<dimension ref=\"");
    match (sheet.rows.first_key_value(), sheet.rows.last_key_value()) {
        (Some((&r0, _)), Some((&r1, _))) => {
            let c0 = sheet
                .rows
                .values()
                .filter_map(|cells| cells.first().map(|(c, _)| *c))
                .min()
                .unwrap_or(0);
            let c1 = sheet
                .rows
                .values()
                .filter_map(|cells| cells.last().map(|(c, _)| *c))
                .max()
                .unwrap_or(0);
            if r0 == r1 && c0 == c1 {
                push_cell_ref(&mut x, r0, c0);
            } else {
                x.push_str(&range_ref(&crate::Range { r0, c0, r1, c1 }));
            }
        }
        _ => x.push_str("A1"),
    }
    x.push_str("\"/>");

    // 보기: 첫 시트만 선택 상태로 둔다(여러 시트가 선택되면 Excel이 시트를 묶어 버린다).
    x.push_str("<sheetViews><sheetView");
    if first {
        x.push_str(" tabSelected=\"1\"");
    }
    x.push_str(" workbookViewId=\"0\"");
    if sheet.freeze > 0 {
        let mut top_left = String::new();
        push_cell_ref(&mut top_left, sheet.freeze, 0);
        let _ = write!(
            x,
            "><pane ySplit=\"{}\" topLeftCell=\"{top_left}\" activePane=\"bottomLeft\" state=\"frozen\"/>\
             <selection pane=\"bottomLeft\" activeCell=\"{top_left}\" sqref=\"{top_left}\"/></sheetView>",
            sheet.freeze
        );
    } else {
        x.push_str("/>");
    }
    x.push_str("</sheetViews>");

    if !sheet.col_widths.is_empty() {
        x.push_str("<cols>");
        for (&col, &chars) in &sheet.col_widths {
            let n = u64::from(col) + 1;
            let _ = write!(x, "<col min=\"{n}\" max=\"{n}\" width=\"");
            push_number(&mut x, excel_width(chars));
            x.push_str("\" customWidth=\"1\"/>");
        }
        x.push_str("</cols>");
    }

    if sheet.rows.is_empty() {
        x.push_str("<sheetData/>");
    } else {
        x.push_str("<sheetData>");
        for (&row, cells) in &sheet.rows {
            let _ = write!(x, "<row r=\"{}\">", u64::from(row) + 1);
            for (col, cell) in cells {
                x.push_str("<c r=\"");
                push_cell_ref(&mut x, row, *col);
                x.push('"');
                let s = styles.id(cell.style);
                if s != 0 {
                    let _ = write!(x, " s=\"{s}\"");
                }
                match &cell.value {
                    Value::Empty => x.push_str("/>"),
                    Value::Text(t) => {
                        let id = strings.id(t);
                        let _ = write!(x, " t=\"s\"><v>{id}</v></c>");
                    }
                    Value::Number(v) => {
                        x.push_str("><v>");
                        push_number(&mut x, *v);
                        x.push_str("</v></c>");
                    }
                    Value::Bool(b) => {
                        x.push_str(if *b {
                            " t=\"b\"><v>1</v></c>"
                        } else {
                            " t=\"b\"><v>0</v></c>"
                        });
                    }
                }
            }
            x.push_str("</row>");
        }
        x.push_str("</sheetData>");
    }

    if let Some(range) = &sheet.autofilter {
        let _ = write!(x, "<autoFilter ref=\"{}\"/>", range_ref(range));
    }
    if !sheet.merges.is_empty() {
        // 넣은 순서와 상관없이 같은 바이트가 되도록 정렬해 적는다.
        let mut merges = sheet.merges.clone();
        merges.sort();
        let _ = write!(x, "<mergeCells count=\"{}\">", merges.len());
        for m in &merges {
            let _ = write!(x, "<mergeCell ref=\"{}\"/>", range_ref(m));
        }
        x.push_str("</mergeCells>");
    }
    x.push_str(
        "<pageMargins left=\"0.7\" right=\"0.7\" top=\"0.75\" bottom=\"0.75\" header=\"0.3\" footer=\"0.3\"/>\
         </worksheet>",
    );
    x
}

// ---------------------------------------------------------------------------
// 공유 문자열과 꾸밈
// ---------------------------------------------------------------------------

fn shared_strings_xml(strings: &Strings<'_>) -> String {
    let bytes: usize = strings.list.iter().map(|s| s.len() + 16).sum();
    let mut x = String::with_capacity(256 + bytes);
    x.push_str(XML_HEAD);
    let _ = write!(
        x,
        "<sst xmlns=\"{NS_MAIN}\" count=\"{}\" uniqueCount=\"{}\">",
        strings.refs,
        strings.list.len()
    );
    for s in &strings.list {
        if needs_preserve(s) {
            x.push_str("<si><t xml:space=\"preserve\">");
        } else {
            x.push_str("<si><t>");
        }
        push_cell_text(&mut x, s);
        x.push_str("</t></si>");
    }
    x.push_str("</sst>");
    x
}

fn styles_xml(styles: &Styles) -> String {
    // 내장 번호가 없는 형식은 164번부터 처음 나온 차례대로 매긴다.
    let mut custom: Vec<String> = Vec::new();
    let mut fmt_ids: Vec<u32> = Vec::with_capacity(styles.list.len());
    for s in &styles.list {
        let (builtin, code) = num_fmt_code(s.fmt);
        let id = match builtin {
            Some(id) => id,
            None => {
                let pos = match custom.iter().position(|c| *c == code) {
                    Some(p) => p,
                    None => {
                        custom.push(code);
                        custom.len() - 1
                    }
                };
                164 + pos as u32
            }
        };
        fmt_ids.push(id);
    }

    let mut x = String::from(XML_HEAD);
    let _ = write!(x, "<styleSheet xmlns=\"{NS_MAIN}\">");
    if !custom.is_empty() {
        let _ = write!(x, "<numFmts count=\"{}\">", custom.len());
        for (i, code) in custom.iter().enumerate() {
            let _ = write!(x, "<numFmt numFmtId=\"{}\" formatCode=\"", 164 + i);
            push_attr(&mut x, code);
            x.push_str("\"/>");
        }
        x.push_str("</numFmts>");
    }
    let font = |bold: bool| {
        format!(
            "<font>{}<sz val=\"11\"/><name val=\"{FONT_NAME}\"/><family val=\"3\"/><charset val=\"129\"/></font>",
            if bold { "<b/>" } else { "" }
        )
    };
    let _ = write!(
        x,
        "<fonts count=\"2\">{}{}</fonts>",
        font(false),
        font(true)
    );
    let fill = |rgb: &str| {
        format!(
            "<fill><patternFill patternType=\"solid\"><fgColor rgb=\"{rgb}\"/><bgColor indexed=\"64\"/></patternFill></fill>"
        )
    };
    let _ = write!(
        x,
        "<fills count=\"4\"><fill><patternFill patternType=\"none\"/></fill>\
         <fill><patternFill patternType=\"gray125\"/></fill>{}{}</fills>",
        fill(HEADER_FILL),
        fill(WARN_FILL)
    );
    x.push_str(
        "<borders count=\"2\"><border><left/><right/><top/><bottom/><diagonal/></border>\
         <border><left/><right/><top/><bottom style=\"thin\"><color auto=\"1\"/></bottom><diagonal/></border></borders>\
         <cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs>",
    );
    let _ = write!(x, "<cellXfs count=\"{}\">", styles.list.len());
    for (s, &fmt_id) in styles.list.iter().zip(&fmt_ids) {
        let font_id = u32::from(s.bold || s.header);
        let fill_id = if s.warn {
            3
        } else if s.header {
            2
        } else {
            0
        };
        let border_id = u32::from(s.header);
        let _ = write!(
            x,
            "<xf numFmtId=\"{fmt_id}\" fontId=\"{font_id}\" fillId=\"{fill_id}\" borderId=\"{border_id}\" xfId=\"0\""
        );
        if fmt_id != 0 {
            x.push_str(" applyNumberFormat=\"1\"");
        }
        if font_id != 0 {
            x.push_str(" applyFont=\"1\"");
        }
        if fill_id != 0 {
            x.push_str(" applyFill=\"1\"");
        }
        if border_id != 0 {
            x.push_str(" applyBorder=\"1\"");
        }
        if s.wrap || s.align_right {
            x.push_str(" applyAlignment=\"1\"><alignment");
            if s.align_right {
                x.push_str(" horizontal=\"right\"");
            }
            if s.wrap {
                x.push_str(" wrapText=\"1\"");
            }
            x.push_str("/></xf>");
        } else {
            x.push_str("/>");
        }
    }
    x.push_str(
        "</cellXfs><cellStyles count=\"1\"><cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/></cellStyles>\
         <dxfs count=\"0\"/><tableStyles count=\"0\"/></styleSheet>",
    );
    x
}
