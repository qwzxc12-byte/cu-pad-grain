//! 보고서 시험: 외부 주소 없음, well-formed, 결과 먼저·부록은 맨 뒤, 없어진 절차 항목 없음, ASTM 번호·void 수,
//! HTML·Excel 숫자 대조, 결정성, 특수 문자, 경계 경우, 크기·시간.

mod common;

use std::collections::BTreeMap;
use std::time::Instant;

use common::{XVal, check_well_formed, format_decimals, links, read_xlsx, table_rows};
use pg_compare::format::{self, Unit, astm_grain_number, astm_text};
use pg_report::sample::{self, SampleOptions};
use pg_report::{AnalysisKind, PadKind, ReportError, ReportInput, build_report};

fn build(input: &ReportInput) -> pg_report::Report {
    build_report(input).unwrap_or_else(|e| panic!("보고서를 만들지 못했습니다: {e}"))
}

fn case_label(code: &str) -> &'static str {
    match code {
        "case1" => "CASE 1",
        "case2" => "CASE 2",
        _ => panic!("{code}"),
    }
}

fn specimen(code: &str) -> &'static str {
    match code {
        "case1" => "CASE 1 접합 pad",
        "case2" => "CASE 2 FIB 구조물",
        _ => panic!("{code}"),
    }
}

fn pos_label(code: &str) -> &'static str {
    match code {
        "single" => "전체",
        "upper" => "위 pad",
        "lower" => "아래 pad",
        _ => panic!("{code}"),
    }
}

/// 함께 보이는 값 묶음을 표시 규칙으로 쓴다(값이 없는 칸은 뺀다).
fn shown(unit: Unit, vals: &[Option<f64>]) -> Vec<String> {
    let present: Vec<f64> = vals.iter().flatten().copied().collect();
    format::texts(unit, &present)
}

/// 통합 문서의 시트 이름(순서대로).
fn sheet_order(book: &common::Book) -> Vec<String> {
    let xml = String::from_utf8(book.files["xl/workbook.xml"].clone()).unwrap();
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(k) = xml[i..].find("<sheet ") {
        let s = i + k;
        let e = xml[s..].find('>').unwrap() + s;
        out.push(common::attr(&xml[s..=e], "name").unwrap());
        i = e;
    }
    out
}

fn assert_no_external(html: &str) {
    for l in links(html) {
        let low = l.to_ascii_lowercase();
        assert!(
            !(low.starts_with("http:") || low.starts_with("https:") || low.starts_with("//")),
            "외부 주소: {l}"
        );
        assert!(
            low.starts_with('#') || low.starts_with("data:"),
            "예상하지 못한 주소: {l}"
        );
    }
    let low = html.to_ascii_lowercase();
    for bad in [
        "http://", "https://", "<script", "url(", "@import", "<link", "<iframe",
    ] {
        assert!(!low.contains(bad), "HTML에 '{bad}'가 있습니다");
    }
    for ev in [" onclick=", " onload=", " onerror=", " onmouseover="] {
        assert!(!low.contains(ev), "이벤트 처리기 {ev}");
    }
}

#[test]
fn a_no_external_addresses() {
    let r = build(&sample::example());
    assert_no_external(&r.html);
    assert!(
        r.html.contains("Kumar 외(2026"),
        "출처는 글로 적어야 합니다"
    );
}

#[test]
fn b_html_is_well_formed_and_uses_screen_words() {
    let r = build(&sample::example());
    let n = check_well_formed(&r.html).unwrap_or_else(|e| panic!("{e}"));
    assert!(n > 500);
    assert!(r.html.starts_with("<!DOCTYPE html>"));
    for s in [
        "한눈 요약",
        "보고서를 만든 시각",
        "측정 완료 20장 · 미산출 0장 · 제외 4장",
        "CASE 1 접합 pad",
        "CASE 2 FIB 구조물",
        "분석 1 결정 size",
        "분석 2 joint void + 결정 size",
        "전체",
        "위 pad",
        "아래 pad",
        "ASTM 번호",
        "void 수",
        "조건 비교",
        "기준 조건: A",
        "기준 조건: J1",
        "정확도 미확인",
        "추정 정밀도",
        "장비 보정 여부 미확인",
        "사용자가 정함",
        "사용자 입력: 스케일 바를 보고 계산",
        "16비트→8비트",
        "2쪽 중 첫 쪽만 분석",
        "ROI 수동 수정",
        "접합선 수동 지정",
        "ROI 확인: 맞음으로 확인",
        "접합선 확인: 확인 안 함",
        "사용자가 뺌",
        "이온빔 영상이 아니라 제외",
        "구조물이 여러 개라 제외",
        "쌍정 경계를 grain 경계로 셉니다",
        "최소 grain 크기",
        "같은 파일: lot7/S2/c2s_S2_1.tif",
        "cu-pad-grain 0.3.0",
        "기본 설정",
    ] {
        assert!(
            r.html.contains(&pg_base::text::html_escape(s)),
            "HTML에 '{s}'가 없습니다"
        );
    }
    // 모든 설정값('고급' 포함)이 표에 있다.
    for key in pg_pipeline::Settings::keys() {
        assert!(
            r.html.contains(&format!("<tr data-key=\"{key}\">")),
            "설정 표에 {key}가 없습니다"
        );
    }
}

#[test]
fn removed_procedure_items_are_absent() {
    let r = build(&sample::example());
    for gone in [
        "가림 기록",
        "가림 상태",
        "수동 비교",
        "확정 후 변경",
        "합격 설정",
        "합격 전 설정",
        "결과 버전",
        "설정 확정",
        "결과 확정 시각",
        "이름 보기",
        "앞 버전",
        "CD 불일치",
        "CD 없음",
        "유형을 사용자가",
        "픽셀 크기가 합격",
        "단독 pad",
        "접합 쌍",
        "따로 고른",
    ] {
        assert!(!r.html.contains(gone), "HTML에 '{gone}'이 남아 있습니다");
    }
    let book = read_xlsx(&r.xlsx);
    for name in sheet_order(&book) {
        for gone in ["가림", "수동 비교", "변경 기록", "앞 버전", "합격"] {
            assert!(!name.contains(gone), "시트 '{name}'");
        }
    }
    for sheet in book.sheets.keys() {
        for cell in book.sheet(sheet).values() {
            if let XVal::Str(s) = &cell.value {
                for gone in ["가림", "수동 비교", "합격 설정", "결과 버전", "확정 후"]
                {
                    assert!(!s.contains(gone), "Excel '{sheet}'에 '{gone}': {s}");
                }
            }
        }
    }
}

#[test]
fn results_come_first_and_appendix_is_last() {
    let r = build(&sample::example());
    let at = |needle: &str| {
        r.html
            .find(needle)
            .unwrap_or_else(|| panic!("HTML에 '{needle}'가 없습니다"))
    };
    let order = [
        "id=\"top\"",
        "id=\"summary\"",
        "id=\"case1\"",
        "id=\"case2\"",
        "id=\"images\"",
        "id=\"maps\"",
        "id=\"excluded\"",
        "id=\"appendix\"",
        "id=\"definitions\"",
        "id=\"methods\"",
        "id=\"records\"",
        "id=\"program\"",
    ];
    for w in order.windows(2) {
        assert!(
            at(w[0]) < at(w[1]),
            "{} 가 {} 보다 뒤에 있습니다",
            w[0],
            w[1]
        );
    }
    let appendix = at("id=\"appendix\"");
    // 설정값·장비 정보·프로그램 버전은 부록에만 있다.
    assert!(at("<tr data-key=") > appendix);
    assert!(at("<dt>프로그램 버전</dt>") > appendix);
    assert!(at("StageT") > appendix || !r.html.contains("StageT"));
    assert!(at("장비 보정 여부 미확인") > appendix);
    // 한눈 요약에 조건 표가 있다.
    let overview = at("<table class=\"overview\">");
    assert!(at("id=\"summary\"") < overview && overview < at("id=\"case1\""));

    // Excel도 결과 요약이 맨 앞, 부록이 맨 뒤.
    let book = read_xlsx(&r.xlsx);
    let names = sheet_order(&book);
    assert_eq!(names.first().map(String::as_str), Some("결과 요약"));
    assert_eq!(names.last().map(String::as_str), Some("부록"));
    let pos = |n: &str| names.iter().position(|x| x == n).unwrap();
    assert!(pos("이미지별") < pos("설정"));
    assert!(pos("grain별 ECD") < pos("설정"));
}

#[test]
fn astm_number_is_shown_for_conditions_and_images() {
    let r = build(&sample::example());
    let book = read_xlsx(&r.xlsx);
    let s = "결과 요약";
    let h = book.header(s);
    let mut rows: BTreeMap<(String, String, String), u32> = BTreeMap::new();
    for row in 1..=book.rows(s) {
        rows.insert(
            (
                book.text(s, row, h["시편"]),
                book.text(s, row, h["조건"]),
                book.text(s, row, h["부위"]),
            ),
            row,
        );
    }
    let ov = table_rows(&r.html, "overview");
    assert_eq!(ov.len() as u32, book.rows(s), "한눈 요약 줄 수");
    let mut checked = 0;
    for tr in &ov {
        let key = (
            specimen(&tr.attrs["data-case"]).to_string(),
            tr.attrs["data-cond"].clone(),
            pos_label(&tr.attrs["data-pos"]).to_string(),
        );
        let row = rows[&key];
        let mean = book.num(s, row, h["평균 절편 길이 (nm)"]);
        let want = astm_text(mean.and_then(astm_grain_number));
        assert_eq!(tr.fields["astm"], want, "{key:?} ASTM");
        if let Some(m) = mean {
            let g = book.num(s, row, h["ASTM 번호"]).unwrap();
            assert!((g - astm_grain_number(m).unwrap()).abs() < 1e-9);
            assert_eq!(
                format_decimals(&book.get(s, row, h["ASTM 번호"]).unwrap().format),
                Some(1)
            );
            checked += 1;
        }
    }
    assert!(checked >= 8, "{checked}");
    // 조건 표·이미지 표에도 있다.
    for tr in table_rows(&r.html, "cond") {
        assert!(tr.fields.contains_key("astm"));
    }
    let imgs = table_rows(&r.html, "img");
    assert!(imgs.len() >= 20);
    assert!(
        imgs.iter()
            .all(|t| t.fields.get("astm").is_some_and(|a| !a.is_empty()))
    );
    let ih = book.header("이미지별");
    let row = 1;
    let v = book
        .num("이미지별", row, ih["평균 절편 합친 값 (nm)"])
        .unwrap();
    let g = book.num("이미지별", row, ih["ASTM 번호"]).unwrap();
    assert!((g - astm_grain_number(v).unwrap()).abs() < 1e-9);
}

#[test]
fn void_count_is_shown_for_joint_analysis() {
    let input = sample::example();
    let r = build(&input);
    // 조건별 기대값: 계산에 들어간 이미지의 void 수 합(찾지 않은 이미지는 뺀다).
    let mut want: BTreeMap<String, u64> = BTreeMap::new();
    let mut pores: BTreeMap<String, u64> = BTreeMap::new();
    for im in input
        .images
        .iter()
        .filter(|i| i.is_included() && i.analysis == AnalysisKind::Joint)
    {
        if let Some(n) = im.bond.as_ref().and_then(|b| b.void_count) {
            *want.entry(im.condition.clone()).or_default() += n;
        }
        if let Some(n) = im.bond.as_ref().and_then(|b| b.pore_count) {
            *pores.entry(im.condition.clone()).or_default() += n;
        }
    }
    // HTML 글자: 계면 void 수 뒤에 주변 pore 수를 붙인다.
    let text = |cond: &str| format!("{} (주변 pore {})", want[cond], pores[cond]);
    assert_eq!(want.len(), 2);
    let ov = table_rows(&r.html, "overview");
    for (cond, n) in &want {
        let tr = ov
            .iter()
            .find(|t| &t.attrs["data-cond"] == cond && t.attrs["data-pos"] == "upper")
            .unwrap();
        assert_eq!(tr.fields["void"], text(cond), "{cond} {n}");
    }
    // 분석 1 조건에는 void 칸 값이 없다.
    let a = ov.iter().find(|t| t.attrs["data-cond"] == "A").unwrap();
    assert!(!a.fields.contains_key("void"));
    // 접합면 표.
    for tr in table_rows(&r.html, "bond") {
        assert_eq!(tr.fields["void"], text(&tr.attrs["data-cond"]));
    }
    // 이미지 표: void를 찾지 않은 이미지는 '-'.
    let html = &r.html;
    let i = html.find("data-img=\"c1p_J2_3\"").unwrap();
    let row = &html[i..i + html[i..].find("</tr>").unwrap()];
    assert!(row.contains("data-f=\"void\">-<"), "{row}");
    // Excel.
    let book = read_xlsx(&r.xlsx);
    let s = "결과 요약";
    let h = book.header(s);
    for row in 1..=book.rows(s) {
        let cond = book.text(s, row, h["조건"]);
        let part = book.text(s, row, h["부위"]);
        match want.get(&cond) {
            Some(n) => assert_eq!(
                book.num(s, row, h["계면 void 수"]),
                Some(*n as f64),
                "{cond} {part}"
            ),
            None => assert_eq!(book.text(s, row, h["계면 void 수"]), "-"),
        }
    }
    let ih = book.header("이미지별");
    let id = ih["이미지 id"];
    let row = (1..=book.rows("이미지별"))
        .find(|&r| book.text("이미지별", r, id) == "c1p_J2_3")
        .unwrap();
    assert_eq!(book.text("이미지별", row, ih["계면 void 수"]), "-");
}

#[test]
fn c_html_numbers_match_xlsx() {
    let r = build(&sample::example());
    let book = read_xlsx(&r.xlsx);
    let sheet = "조건 요약";
    let h = book.header(sheet);
    let col = |name: &str| {
        *h.get(name)
            .unwrap_or_else(|| panic!("열 '{name}'이 없습니다: {h:?}"))
    };
    let mut rows: BTreeMap<(String, String, String), u32> = BTreeMap::new();
    for row in 1..=book.rows(sheet) {
        rows.insert(
            (
                book.text(sheet, row, col("CASE")),
                book.text(sheet, row, col("부위")),
                book.text(sheet, row, col("조건")),
            ),
            row,
        );
    }
    let cond_rows = table_rows(&r.html, "cond");
    assert!(cond_rows.len() >= 9, "조건 표 행: {}", cond_rows.len());
    for tr in &cond_rows {
        let key = (
            case_label(&tr.attrs["data-case"]).to_string(),
            pos_label(&tr.attrs["data-pos"]).to_string(),
            tr.attrs["data-cond"].clone(),
        );
        let row = *rows
            .get(&key)
            .unwrap_or_else(|| panic!("Excel에 {key:?} 행이 없습니다"));
        let n = |c: &str| book.num(sheet, row, col(c));
        assert_eq!(
            tr.fields["n"],
            format!("{}", n("die 수").unwrap()),
            "{key:?} die 수"
        );
        let set = shown(
            Unit::Nm,
            &[
                n("평균 절편 길이 (nm)"),
                n("95% 하한 (nm)"),
                n("95% 상한 (nm)"),
                n("추정 정밀도 반폭 (nm)"),
            ],
        );
        if let Some(m) = set.first() {
            assert_eq!(&tr.fields["mean"], m, "{key:?} 평균");
            let cell = book.get(sheet, row, col("평균 절편 길이 (nm)")).unwrap();
            let want = m.split('.').nth(1).map_or(0, str::len);
            assert_eq!(format_decimals(&cell.format), Some(want), "{key:?}");
        } else {
            assert_eq!(tr.fields["mean"], "미산출");
        }
        if set.len() == 4 {
            assert_eq!(tr.fields["lo"], set[1], "{key:?} 하한");
            assert_eq!(tr.fields["hi"], set[2], "{key:?} 상한");
            assert_eq!(tr.fields["hw"], set[3], "{key:?} 반폭");
        } else {
            assert!(!tr.fields.contains_key("lo"));
        }
        assert_eq!(
            tr.fields["astm"],
            astm_text(n("평균 절편 길이 (nm)").and_then(astm_grain_number))
        );
        for (f, cols, unit) in [
            (
                "h",
                ["가로 평균 (nm)", "가로 하한 (nm)", "가로 상한 (nm)"],
                Unit::Nm,
            ),
            (
                "v",
                ["세로 평균 (nm)", "세로 하한 (nm)", "세로 상한 (nm)"],
                Unit::Nm,
            ),
            (
                "ecd",
                ["평균 ECD (nm)", "ECD 하한 (nm)", "ECD 상한 (nm)"],
                Unit::Nm,
            ),
            (
                "area_weighted_ecd",
                ["면적 가중 ECD (nm)", "면적 가중 ECD 하한 (nm)", "면적 가중 ECD 상한 (nm)"],
                Unit::Nm,
            ),
        ] {
            let s = shown(unit, &[n(cols[0]), n(cols[1]), n(cols[2])]);
            match s.first() {
                Some(m) => assert_eq!(&tr.fields[f], m, "{key:?} {f}"),
                None => assert_eq!(tr.fields[f], "미산출", "{key:?} {f}"),
            }
        }
    }

    // 기준 대비 차이.
    let diff_rows = table_rows(&r.html, "diff");
    assert!(!diff_rows.is_empty());
    for tr in &diff_rows {
        let key = (
            case_label(&tr.attrs["data-case"]).to_string(),
            pos_label(&tr.attrs["data-pos"]).to_string(),
            tr.attrs["data-cond"].clone(),
        );
        let row = rows[&key];
        let n = |c: &str| book.num(sheet, row, col(c));
        let set = shown(
            Unit::Nm,
            &[
                n("기준 대비 차이 (nm)"),
                n("차이 하한 (nm)"),
                n("차이 상한 (nm)"),
                n("차이 반폭 (nm)"),
            ],
        );
        assert_eq!(&tr.fields["d"], &set[0], "{key:?} 차이");
        let weighted = shown(Unit::Nm, &[
            n("면적 가중 ECD 차이 (nm)"),
            n("면적 가중 ECD 차이 하한 (nm)"),
            n("면적 가중 ECD 차이 상한 (nm)"),
        ]);
        if let Some(m) = weighted.first() {
            assert_eq!(&tr.fields["d_area_weighted_ecd"], m, "{key:?} 면적 가중 ECD 차이");
        }
        if set.len() == 4 {
            assert_eq!(tr.fields["dlo"], set[1]);
            assert_eq!(tr.fields["dhi"], set[2]);
        }
        let rel = n("변화율 (참고)").unwrap();
        assert_eq!(
            tr.fields["rel"],
            format!("{}%", format::signed(&format::text(Unit::Percent, rel)))
        );
    }

    // 한눈 요약의 평균·신뢰구간은 조건 표와 같은 글자.
    let ov = table_rows(&r.html, "overview");
    for tr in &ov {
        let c = cond_rows
            .iter()
            .find(|c| {
                c.attrs["data-case"] == tr.attrs["data-case"]
                    && c.attrs["data-pos"] == tr.attrs["data-pos"]
                    && c.attrs["data-cond"] == tr.attrs["data-cond"]
            })
            .unwrap();
        for f in ["mean", "astm", "ecd", "area_weighted_ecd"] {
            assert_eq!(tr.fields[f], c.fields[f], "{:?} {f}", tr.attrs);
        }
        if let Some(lo) = c.fields.get("lo") {
            assert_eq!(&tr.fields["lo"], lo);
        }
    }

    // 접합면 지표.
    let bs = "접합면 지표(조건)";
    let bh = book.header(bs);
    let bcol = |name: &str| {
        *bh.get(name)
            .unwrap_or_else(|| panic!("열 '{name}'이 없습니다"))
    };
    let bond_rows = table_rows(&r.html, "bond");
    assert_eq!(bond_rows.len(), 2);
    for tr in &bond_rows {
        let case = case_label(&tr.attrs["data-case"]);
        let cond = &tr.attrs["data-cond"];
        let row = (1..=book.rows(bs))
            .find(|&r| {
                book.text(bs, r, bcol("CASE")) == case && &book.text(bs, r, bcol("조건")) == cond
            })
            .unwrap();
        let n = |c: &str| book.num(bs, row, bcol(c));
        let bif = shown(
            Unit::Percent,
            &[n("BIF"), n("BIF 95% 하한"), n("BIF 95% 상한")],
        );
        assert_eq!(tr.fields["bif"], bif[0]);
        if bif.len() == 3 {
            assert_eq!(tr.fields["biflo"], bif[1]);
            assert_eq!(tr.fields["bifhi"], bif[2]);
        }
        let gpd = shown(
            Unit::Ratio,
            &[
                n("GPD"),
                n("GPD 95% 하한"),
                n("GPD 95% 상한"),
                n("GPD 반폭"),
            ],
        );
        assert_eq!(tr.fields["gpd"], gpd[0]);
        if gpd.len() == 4 {
            assert_eq!(tr.fields["gpdlo"], gpd[1]);
            assert_eq!(tr.fields["gpdhi"], gpd[2]);
        }
    }

    // 다른 시트도 있고 비어 있지 않다.
    for (s, min_rows) in [
        ("결과 요약", 9),
        ("이미지별", 20),
        ("절편 길이", 100),
        ("grain별 ECD", 100),
        ("접합면 지표(이미지)", 6),
        ("설정", pg_pipeline::Settings::keys().len() as u32 * 2),
        ("제외 이미지", 4),
        ("윤곽·접합선", 20),
        ("부록", 10),
    ] {
        assert!(
            book.rows(s) >= min_rows,
            "시트 '{s}' 행 수 {}",
            book.rows(s)
        );
    }
    let sh = book.header("설정");
    let keys: Vec<String> = (1..=book.rows("설정"))
        .map(|r| book.text("설정", r, sh["키"]))
        .collect();
    for key in pg_pipeline::Settings::keys() {
        assert!(keys.iter().filter(|k| *k == key).count() == 2, "설정 {key}");
    }
    let ih = book.header("이미지별");
    let v = book
        .num("이미지별", 1, ih["평균 절편 합친 값 (nm)"])
        .unwrap();
    assert!(v.fract() != 0.0, "원값이어야 합니다: {v}");
}

#[test]
fn d_same_input_same_bytes_and_upload_order_does_not_matter() {
    let input = sample::example();
    let a = build(&input);
    let b = build(&input);
    assert_eq!(a.html, b.html);
    assert_eq!(a.xlsx, b.xlsx);
    let mut shuffled = input.clone();
    shuffled.images.reverse();
    let mut rng = pg_base::rng::Xoshiro256StarStar::new(12345);
    rng.shuffle(&mut shuffled.images);
    let c = build(&shuffled);
    assert_eq!(a.html, c.html, "올린 순서에 따라 HTML이 달라졌습니다");
    assert_eq!(a.xlsx, c.xlsx, "올린 순서에 따라 Excel이 달라졌습니다");
}

#[test]
fn e_special_characters_are_escaped() {
    let mut input = sample::example();
    let evil = "<script>alert('x')</script> & \"따옴표\" 'a' 😀";
    input.header.title = format!("제목 {evil}");
    input.header.author = "홍길동 <hong@example>".into();
    input.header.memo = "첫 줄 <b>굵게</b>\n둘째 줄 & 셋째\n😀 끝".into();
    for im in &mut input.images {
        if im.condition == "B" {
            im.condition = format!("B {evil}\n줄");
        }
        im.file_name = format!("{}<&>\"'.tif", im.file_name);
    }
    for o in &mut input.compare.condition_order {
        if o == "B" {
            *o = format!("B {evil}\n줄");
        }
    }
    let r = build(&input);
    assert!(
        !r.html.contains("<script"),
        "스크립트 태그가 새어 나왔습니다"
    );
    assert!(!r.html.contains("<b>굵게"));
    assert!(
        r.html
            .contains("&lt;script&gt;alert(&#39;x&#39;)&lt;/script&gt; &amp; &quot;따옴표&quot;")
    );
    assert!(r.html.contains("😀"));
    assert!(
        r.html
            .contains("첫 줄 &lt;b&gt;굵게&lt;/b&gt;\n둘째 줄 &amp; 셋째\n😀 끝")
    );
    check_well_formed(&r.html).unwrap_or_else(|e| panic!("{e}"));
    assert_no_external(&r.html);
    let book = read_xlsx(&r.xlsx);
    let h = book.header("결과 요약");
    let conds: Vec<String> = (1..=book.rows("결과 요약"))
        .map(|row| book.text("결과 요약", row, h["조건"]))
        .collect();
    assert!(conds.contains(&format!("B {evil}\n줄")), "{conds:?}");
    let memo_row = (0..=book.rows("부록"))
        .find(|&r| book.text("부록", r, 0) == "메모")
        .unwrap();
    assert_eq!(book.text("부록", memo_row, 1), input.header.memo);
}

#[test]
fn f_edge_cases_do_not_break() {
    // 조건 1개·이미지 1장.
    let r = build(&sample::minimal());
    check_well_formed(&r.html).unwrap();
    assert!(
        r.html.contains("Cu pad grain size 보고서"),
        "빈 제목은 기본 제목"
    );
    assert!(
        r.html
            .contains("이미지가 1장뿐이라 신뢰구간을 낼 수 없습니다")
    );
    assert!(!r.html.contains("<h3>조건 비교</h3>"));
    let book = read_xlsx(&r.xlsx);
    assert_eq!(book.rows("조건 요약"), 1);
    assert_eq!(book.rows("결과 요약"), 1);

    // 분석 2가 없는 경우: 접합면 칸과 절이 없다.
    let mut input = sample::example();
    input.images.retain(|i| i.pad_kind == PadKind::Single);
    let r = build(&input);
    check_well_formed(&r.html).unwrap();
    assert!(!r.html.contains("접합면 (BIF·GPD·void 수·IVL)</h3>"));
    assert!(!r.html.contains("<th scope=\"col\">void 수</th>"));
    read_xlsx(&r.xlsx);

    // 한 조건의 값이 모두 미산출.
    let mut input = sample::example();
    for im in &mut input.images {
        if im.condition == "C" {
            for p in &mut im.parts {
                p.combined_nm = None;
                p.horizontal_nm = None;
                p.vertical_nm = None;
                p.mean_ecd_nm = None;
            }
        }
    }
    let r = build(&input);
    check_well_formed(&r.html).unwrap();
    assert!(r.html.contains("미산출"));
    read_xlsx(&r.xlsx);

    // 그림이 없는 이미지. 기준 조건을 주지 않아도 첫 조건이 기준이 된다.
    let input = sample::example_with(&SampleOptions {
        figure_w: 0,
        figure_h: 0,
        grains_per_part: 0,
        noise_amp: 0,
    });
    assert!(input.compare.reference.is_none());
    let r = build(&input);
    check_well_formed(&r.html).unwrap();
    assert!(!r.html.contains("기준 조건이 없어"));
    assert!(r.html.contains("기준 조건: S1"));
    assert!(r.html.contains("표시할 grain이 없습니다."));

    // 이미지가 하나도 없어도 깨지지 않는다.
    let mut input = sample::minimal();
    input.images.clear();
    let r = build(&input);
    check_well_formed(&r.html).unwrap();
    assert!(r.html.contains("분석한 이미지가 없습니다."));
}

#[test]
fn g_twenty_images_size_and_time() {
    let input = sample::large(20, 3072, 2048);
    let t = Instant::now();
    let r = build(&input);
    let ms = t.elapsed().as_millis();
    eprintln!(
        "20장 보고서: HTML {:.2} MB, Excel {:.2} MB, {} ms",
        r.html.len() as f64 / 1e6,
        r.xlsx.len() as f64 / 1e6,
        ms
    );
    assert!(
        r.html.len() < 15_000_000,
        "HTML이 15MB를 넘습니다: {}",
        r.html.len()
    );
    check_well_formed(&r.html).unwrap();
    assert_eq!(r.html.matches("width=\"1280\" height=\"853\"").count(), 20);
    let book = read_xlsx(&r.xlsx);
    assert_eq!(book.rows("grain별 ECD"), 20 * 1500);
}

#[test]
fn not_finished_is_refused() {
    let mut input = sample::example();
    input.confirmed_at.clear();
    assert_eq!(build_report(&input).unwrap_err(), ReportError::NotConfirmed);
    let msg = ReportError::NotConfirmed.to_string();
    assert!(msg.contains("분석"), "{msg}");
    assert!(!msg.contains("확정"), "{msg}");
}

#[test]
fn bad_input_returns_errors_without_panic() {
    let base = sample::example();
    let mut cases: Vec<ReportInput> = Vec::new();
    let mut a = base.clone();
    for im in &mut a.images {
        if !im.is_unanalyzed() {
            im.pixel_w_nm = f64::NAN;
            break;
        }
    }
    cases.push(a);
    let mut b = base.clone();
    for im in &mut b.images {
        if let Some(f) = &mut im.figure {
            f.gray.pop();
            break;
        }
    }
    cases.push(b);
    let mut c = base.clone();
    let dup = c.images[0].clone();
    c.images.push(dup);
    cases.push(c);
    let mut d = base.clone();
    d.case_settings.clear();
    cases.push(d);
    let mut e = base.clone();
    for im in &mut e.images {
        if let Some(p) = im.parts.first_mut() {
            p.combined_nm = Some(-1.0);
            break;
        }
    }
    cases.push(e);
    let mut f = base.clone();
    f.header.memo = "가".repeat(30_000);
    cases.push(f);
    let mut g = base.clone();
    for im in &mut g.images {
        if im.pad_kind == PadKind::Pair {
            im.parts.truncate(1);
            im.parts[0].position = pg_compare::Position::Single;
            break;
        }
    }
    cases.push(g);
    // 분석 종류와 pad 유형이 어긋난다.
    let mut h = base.clone();
    for im in &mut h.images {
        if im.pad_kind == PadKind::Pair {
            im.analysis = AnalysisKind::Grain;
            break;
        }
    }
    cases.push(h);
    // void 비율이 1을 넘는다.
    let mut i = base.clone();
    for im in &mut i.images {
        if let Some(b) = &mut im.bond {
            b.void_coverage = Some(2.0);
            break;
        }
    }
    cases.push(i);
    for (k, input) in cases.iter().enumerate() {
        match build_report(input) {
            Err(ReportError::InvalidInput { .. }) => {}
            other => panic!("{k}번 입력은 InvalidInput이어야 합니다: {other:?}"),
        }
    }
}

#[test]
fn json_round_trip_old_keys_and_errors() {
    let input = sample::example();
    let json = input.to_json().to_json();
    let back = ReportInput::from_json_str(&json).unwrap();
    assert_eq!(back, input);
    assert_eq!(build(&back).html, build(&input).html);

    // 없어진 절차의 키가 남아 있어도 읽는다(읽지 않고 넘어간다).
    let mut v = pg_base::Value::parse(&json).unwrap();
    if let pg_base::Value::Obj(fields) = &mut v {
        for (k, val) in [
            ("result_version", "3"),
            ("blind_events", r#"[{"at":"t","kind":"names_shown"}]"#),
            ("changes", r#"[{"kind":"input_error","items":["x"]}]"#),
            ("previous_versions", r#"[{"version":1}]"#),
            ("manual_records", r#"[{"case":"case1"}]"#),
        ] {
            fields.push((k.to_string(), pg_base::Value::parse(val).unwrap()));
        }
        for (k, val) in fields.iter_mut() {
            if k == "case_settings"
                && let pg_base::Value::Arr(list) = val
                && let Some(pg_base::Value::Obj(cs)) = list.first_mut()
            {
                cs.push((
                    "accepted".into(),
                    pg_base::Value::parse(r#"{"label":"x"}"#).unwrap(),
                ));
            }
            if k == "images"
                && let pg_base::Value::Arr(list) = val
                && let Some(pg_base::Value::Obj(im)) = list.first_mut()
            {
                im.push(("cd_nm".into(), pg_base::Value::from(5000.0)));
                im.push(("cd_flagged".into(), pg_base::Value::Bool(true)));
                im.push(("pad_kind_by_user".into(), pg_base::Value::Bool(true)));
            }
        }
    }
    assert_eq!(ReportInput::from_json(&v).unwrap(), input);

    // 위치가 들어간 오류.
    let mut v = pg_base::Value::parse(&json).unwrap();
    if let pg_base::Value::Obj(fields) = &mut v {
        for (k, val) in fields.iter_mut() {
            if k == "images"
                && let pg_base::Value::Arr(list) = val
                && let Some(pg_base::Value::Obj(im)) = list.get_mut(2)
            {
                for (k2, v2) in im.iter_mut() {
                    if k2 == "pixel_w_nm" {
                        *v2 = pg_base::Value::from("2.5");
                    }
                }
            }
        }
    }
    match ReportInput::from_json(&v) {
        Err(ReportError::Json { path, .. }) => assert_eq!(path, "images[2].pixel_w_nm"),
        other => panic!("{other:?}"),
    }
    assert!(ReportInput::from_json_str("{\"schema_version\": 99}").is_err());
    assert!(ReportInput::from_json_str("[1,2]").is_err());
    assert!(ReportInput::from_json_str("{\"images\": [{\"condition\": \"A\"}]}").is_err());
    // 경계 마스크를 구간 길이로 줄 수 있다. analysis가 없으면 pad 유형으로 정한다.
    let small = r#"{"confirmed_at":"t","case_settings":[{"case":"case1"}],
        "images":[{"id":"x","condition":"A","case":"case1","pixel_w_nm":2,"pixel_h_nm":2,
        "parts":[{"position":"single","combined_nm":100}],
        "figure":{"width":2,"height":2,"gray_b64":"AAAAAA==","boundary_runs":[1,2,1]}}]}"#;
    let parsed = ReportInput::from_json_str(small).unwrap();
    assert_eq!(parsed.images[0].analysis, AnalysisKind::Grain);
    let fig = parsed.images[0].figure.as_ref().unwrap();
    assert_eq!(fig.boundary, vec![0, 1, 1, 0]);
    build(&parsed);
    let bad = small.replace("[1,2,1]", "[1,2,2]");
    assert!(ReportInput::from_json_str(&bad).is_err());
    let bad = small.replace(
        "\"case\":\"case1\",\"pixel",
        "\"case\":\"case1\",\"analysis\":\"x\",\"pixel",
    );
    assert!(ReportInput::from_json_str(&bad).is_err());
    // void 수.
    let joint = small
        .replace("\"position\":\"single\"", "\"position\":\"upper\"")
        .replace(
            "\"pixel_w_nm\":2,",
            "\"pixel_w_nm\":2,\"pad_kind\":\"pair\",\"bond\":{\"void_count\":4,\"void_coverage\":0.1},",
        );
    let parsed = ReportInput::from_json_str(&joint).unwrap();
    assert_eq!(parsed.images[0].analysis, AnalysisKind::Joint);
    assert_eq!(
        parsed.images[0].bond.as_ref().and_then(|b| b.void_count),
        Some(4)
    );
    let r = build(&parsed);
    assert!(r.html.contains("data-f=\"void\">4<"));
}

#[test]
fn file_names_are_safe() {
    let mut input = sample::example();
    input.header.title = "a/b:c*?\"<>|".into();
    let (h, x) = pg_report::suggested_file_names(&input);
    assert_eq!(h, "a_b_c______.html");
    assert_eq!(x, "a_b_c______.xlsx");
    input.header.title.clear();
    assert_eq!(
        pg_report::suggested_file_names(&input).0,
        "Cu pad grain size 보고서.html"
    );
}

#[test]
fn value_definitions_are_in_html_and_xlsx() {
    let r = build(&sample::example());
    assert!(r.html.contains("id=\"definitions\""));
    assert!(r.html.contains("href=\"#definitions\""));
    for needle in [
        "ASTM E112·E1382 절편법",
        "쌍정 경계도 grain 경계로 셉니다",
        "−6.643856",
        "개수 평균",
        "잘리지 않은 grain만",
        "양쪽 pad에 걸친 grain이 차지하는 길이의 비율",
        "평균 ECD 가운데 큰 값으로 나눈",
        "접합면을 따라 찾은 void의 개수",
    ] {
        assert!(r.html.contains(needle), "HTML에 '{needle}'가 없습니다");
    }
    let book = read_xlsx(&r.xlsx);
    let sheet = book.sheet("부록");
    let texts: Vec<String> = sheet
        .keys()
        .map(|&(row, col)| book.text("부록", row, col))
        .collect();
    assert!(texts.iter().any(|t| t == "값의 정의"));
    assert!(texts.iter().any(|t| t == "프로그램 버전"));
    for (name, def) in [
        ("평균 절편 길이", "ASTM E112·E1382 절편법"),
        ("ASTM 번호", "6.643856"),
        ("평균 ECD", "개수 평균"),
        ("면적 가중 ECD", "∑(넓이 × ECD)"),
        ("BIF (접합면 지표)", "걸친 grain"),
        ("GPD (접합면 지표)", "평균 깊이"),
        (
            "계면 void 수와 주변 pore 수 (분석 2)",
            "주변 pore는 띠 안의 나머지",
        ),
    ] {
        assert!(
            texts.iter().any(|t| t == name),
            "Excel에 '{name}' 줄이 없습니다"
        );
        assert!(
            texts.iter().any(|t| t.contains(def)),
            "Excel에 '{def}' 정의가 없습니다"
        );
    }
}

#[test]
fn xlsx_strings_and_numbers_are_typed() {
    let r = build(&sample::example());
    let book = read_xlsx(&r.xlsx);
    let h = book.header("grain별 ECD");
    let cell = book.get("grain별 ECD", 1, h["ECD (nm)"]).unwrap();
    assert!(matches!(cell.value, XVal::Num(_)));
    let sheet_xml: Vec<String> = book
        .files
        .iter()
        .filter(|(k, _)| k.starts_with("xl/worksheets/sheet"))
        .map(|(_, v)| String::from_utf8(v.clone()).unwrap())
        .collect();
    assert_eq!(sheet_xml.len(), 12);
    let with_filter = sheet_xml
        .iter()
        .filter(|x| x.contains("<autoFilter"))
        .count();
    let with_freeze = sheet_xml
        .iter()
        .filter(|x| x.contains("state=\"frozen\""))
        .count();
    assert!(
        with_filter >= 11 && with_freeze >= 11,
        "필터 {with_filter}, 고정 {with_freeze}"
    );
}

#[test]
fn device_records_render_as_promised() {
    let mut input = sample::example();
    // 장비 정보 원문과 '잠정'.
    let first = input
        .images
        .iter_mut()
        .find(|i| i.id == "c1p_J1_1")
        .unwrap();
    first.pixel_note = "원문 PixelWidth=2.5e-09 ([Scan]), 길이 단위는 미터로 읽음 — 잠정".into();
    first.capture.stage_tilt_raw =
        Some("원문 StageT=0.907571 ([Stage]), 각도 단위는 라디안으로 읽음 — 잠정".into());
    // 분석하지 않은 전자빔 이미지에 0 화소 크기와 분석 2 값이 와도 '-'로 적는다.
    let eb = input.images.iter_mut().find(|i| i.id == "eb_1").unwrap();
    eb.pixel_w_nm = 0.0;
    eb.pixel_h_nm = 0.0;
    eb.pad_kind = PadKind::Pair;
    eb.analysis = AnalysisKind::Joint;
    eb.bond_line = Some(pg_compare::BondLineSource::Confirmed);
    // 원본 형식: PNG는 장비 정보가 없다고 적는다.
    let png = input
        .images
        .iter_mut()
        .find(|i| i.id == "c2s_S1_1")
        .unwrap();
    png.source.format = "PNG".into();
    // 확인하지 않은 후보 접합선.
    let pair = input
        .images
        .iter_mut()
        .find(|i| i.id == "c1p_J1_2")
        .unwrap();
    pair.bond_line = None;
    pair.bond_line_candidate = true;
    let r = build(&input);
    check_well_formed(&r.html).unwrap();
    let html = &r.html;
    for w in [
        "PixelWidth=2.5e-09",
        "StageT=0.907571",
        "잠정",
        "라디안",
        "미터",
        "접합선 후보(확인 안 함)",
        "PNG (장비 정보 없음) 3072×2188 px",
        "TIFF 3072×2188 px",
    ] {
        assert!(html.contains(w), "HTML에 '{w}'가 없습니다");
    }
    assert!(!html.contains("0 × 0"), "0 nm/px가 적혔습니다");
    assert!(!html.contains("분석 영역 선이 Cu를 자르는 곳은 ½ 절편으로 셉니다"));
    let appendix = html.find("id=\"appendix\"").unwrap();
    assert!(html.find("StageT=0.907571").unwrap() > appendix);

    let book = read_xlsx(&r.xlsx);
    let ih = book.header("이미지별");
    let id_col = ih["이미지 id"];
    let rows = book.rows("이미지별");
    let row_of = |id: &str| {
        (1..=rows)
            .find(|&r| book.text("이미지별", r, id_col) == id)
            .unwrap()
    };
    assert_eq!(
        book.text("이미지별", row_of("c2s_S1_1"), ih["원본 형식"]),
        "PNG (장비 정보 없음)"
    );
    assert_eq!(
        book.text("이미지별", row_of("c1p_J1_1"), ih["원본 형식"]),
        "TIFF"
    );
    let e = row_of("eb_1");
    assert_eq!(book.text("이미지별", e, ih["픽셀 가로 (nm/px)"]), "-");
    assert_eq!(book.text("이미지별", e, ih["접합선"]), "-");
    assert_eq!(book.text("이미지별", e, ih["분석"]), "-");
    assert_eq!(
        book.text("이미지별", row_of("c1p_J1_2"), ih["접합선"]),
        "후보(확인 안 함)"
    );
    let a1 = row_of("c1p_J1_1");
    assert!(
        book.text("이미지별", a1, ih["스테이지 기울기 원문 (단위 잠정)"])
            .contains("StageT")
    );
    assert!(
        book.text("이미지별", a1, ih["픽셀 크기 원문·입력 출처"])
            .contains("PixelWidth")
    );
    assert!(
        book.text("이미지별", a1, ih["확인 기록"])
            .contains("ROI 확인")
    );
    let back = ReportInput::from_json(&input.to_json()).unwrap();
    assert_eq!(back, input);
}

#[test]
fn region_source_is_written_to_html_and_excel() {
    use pg_report::RegionSource;
    let input = sample::example();
    let r = build(&input);
    check_well_formed(&r.html).unwrap();
    assert!(r.html.contains("Cu 자동 ROI"));
    assert!(r.html.contains("ROI 수동 수정"));
    assert!(r.html.contains("<tr data-key=\"auto_cu_roi\">"));

    let book = read_xlsx(&r.xlsx);
    let ih = book.header("이미지별");
    let id_col = ih["이미지 id"];
    let rows = book.rows("이미지별");
    let row_of = |id: &str| {
        (1..=rows)
            .find(|&r| book.text("이미지별", r, id_col) == id)
            .unwrap()
    };
    assert_eq!(
        book.text("이미지별", row_of("c1s_A1"), ih["분석 영역"]),
        "Cu 자동 ROI"
    );
    assert_eq!(
        book.text("이미지별", row_of("c1s_C1"), ih["분석 영역"]),
        "ROI 수동 수정"
    );

    // 이 칸이 없으면 Cu 자동 ROI(고쳤으면 'ROI 수동 수정')로 읽는다.
    let v = input.to_json();
    let mut old = v.clone();
    if let pg_base::Value::Obj(top) = &mut old {
        for (k, val) in top.iter_mut() {
            if let (true, pg_base::Value::Arr(ims)) = (k == "images", val) {
                for im in ims {
                    if let pg_base::Value::Obj(f) = im {
                        f.retain(|(k, _)| k != "region_source");
                    }
                }
            }
        }
    }
    let back = ReportInput::from_json(&old).unwrap();
    let get = |id: &str| back.images.iter().find(|i| i.id == id).unwrap();
    assert_eq!(get("c1s_A1").region_source, RegionSource::CuRoiAuto);
    assert_eq!(get("c1s_C1").region_source, RegionSource::CuRoiEdited);
    // 모르는 값은 위치를 적은 오류.
    let mut bad = v;
    if let pg_base::Value::Obj(top) = &mut bad {
        for (k, val) in top.iter_mut() {
            if let (true, pg_base::Value::Arr(ims)) = (k == "images", val)
                && let Some(pg_base::Value::Obj(f)) = ims.first_mut()
            {
                for (fk, fv) in f.iter_mut() {
                    if fk == "region_source" {
                        *fv = pg_base::Value::from("roi?");
                    }
                }
            }
        }
    }
    assert!(ReportInput::from_json(&bad).is_err());
}

#[test]
fn ivl_and_void_list_are_reported() {
    let input = sample::example();
    let r = build(&input);
    // 조건 IVL = 확정 void 길이 합 / 겹침 길이 합(계산에 들어간 분석 2 이미지 가운데 IVL이 있는 것).
    let mut sums: BTreeMap<String, (f64, f64)> = BTreeMap::new();
    let mut n_voids = 0usize;
    for im in input.images.iter().filter(|i| !i.is_unanalyzed()) {
        if let Some(b) = &im.bond {
            n_voids += b.voids.len();
            if im.is_included()
                && im.analysis == AnalysisKind::Joint
                && let Some(v) = b.void_length_nm
            {
                let e = sums.entry(im.condition.clone()).or_default();
                e.0 += v;
                e.1 += b.overlap_length_nm;
            }
        }
    }
    assert!(!sums.is_empty());
    let book = read_xlsx(&r.xlsx);
    let s = "결과 요약";
    let h = book.header(s);
    for row in 1..=book.rows(s) {
        let cond = book.text(s, row, h["조건"]);
        match sums.get(&cond) {
            Some(&(v, o)) => {
                let got = book.num(s, row, h["IVL"]).unwrap();
                assert!((got - v / o).abs() < 1e-12, "{cond}: {got}");
            }
            None => assert_eq!(book.text(s, row, h["IVL"]), "-"),
        }
    }
    // HTML 표에 IVL 칸이 있고, void를 찾지 않은 이미지는 '미산출'.
    for tr in table_rows(&r.html, "bond") {
        assert!(tr.fields.contains_key("ivl") && tr.fields.contains_key("ivls"));
    }
    let html = &r.html;
    let i = html.find("data-img=\"c1p_J2_3\"").unwrap();
    let row = &html[i..i + html[i..].find("</tr>").unwrap()];
    assert!(row.contains("data-f=\"ivl\">미산출<"), "{row}");
    assert!(html.contains("IVL (분석 2)"));
    // Excel 'void 목록': void마다 한 줄, 숫자는 원값.
    let vs = "void 목록";
    assert_eq!(book.rows(vs) as usize, n_voids);
    let vh = book.header(vs);
    let first = input
        .images
        .iter()
        .filter(|i| !i.is_unanalyzed())
        .filter_map(|i| {
            i.bond
                .as_ref()
                .and_then(|b| b.voids.first())
                .map(|v| (i, v))
        })
        .next();
    let (im, v) = first.unwrap();
    let row = (1..=book.rows(vs))
        .find(|&r| book.text(vs, r, vh["이미지 id"]) == im.id)
        .unwrap();
    assert_eq!(
        book.num(vs, row, vh["폭 (nm, 접합선 방향)"]),
        Some(v.width_nm)
    );
    assert_eq!(book.text(vs, row, vh["등급"]), v.grade.label());
    // JSON으로 쓰고 다시 읽어도 같다.
    let back = ReportInput::from_json(&input.to_json()).unwrap();
    assert_eq!(back, input);
}
