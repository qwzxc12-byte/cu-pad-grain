//! Excel 보고서. 숫자는 반올림하지 않은 원값을 숫자 칸으로 넣고, HTML과 같은 자릿수의 표시 형식을 붙인다.
//! 모든 표 시트는 머리 행 고정, 열 폭, 자동 필터를 둔다.
//!
//! 시트 순서는 HTML과 같이 결과 먼저: 결과 요약 → 조건 요약 → 접합면 지표(조건) → 이미지별 → 절편 길이 →
//! grain별 ECD → 접합면 지표(이미지) → void 목록 → 제외 이미지 → 윤곽·접합선 → 설정 → 부록.

use pg_compare::format::{Unit, astm_grain_number, conf_label};
use pg_compare::{BondStatus, Case, Position, ReferenceState, StatStatus};
use pg_pipeline::{SettingValue, Settings, Tier};
use pg_xlsx::{Cell, NumFmt, Sheet, Workbook};

use crate::html::{bond_by_image, image_gpd};
use crate::model::*;
use crate::num::{self, Set};
use crate::prepare::Prepared;
use crate::{ReportError, XLSX_MAX_DATA_ROWS, status};

fn xe(e: pg_xlsx::XlsxError) -> ReportError {
    ReportError::Xlsx(e.to_string())
}

/// Excel 칸 글자 한도(UTF-16 32767) 안으로 자른다.
fn fit(s: &str) -> String {
    let mut units = 0usize;
    let mut out = String::new();
    for ch in s.chars() {
        let u = ch.len_utf16();
        if units + u > 32_000 {
            out.push('…');
            return out;
        }
        units += u;
        out.push(ch);
    }
    out
}

fn t(s: &str) -> Cell {
    Cell::text(fit(s))
}

fn n(v: f64) -> Cell {
    Cell::number(v)
}

fn nf(v: f64, fmt: NumFmt) -> Cell {
    Cell::number(v).fmt(fmt)
}

fn int(v: u64) -> Cell {
    Cell::number(v as f64)
}

/// 한 값(nm 등)을 표시 규칙의 자릿수로.
fn one(unit: Unit, v: Option<f64>) -> Cell {
    match v {
        Some(v) if v.is_finite() => nf(v, num::numfmt(unit, &[v])),
        _ => Cell::text("미산출"),
    }
}

/// ASTM 번호(평균 절편 길이에서, 소수 1자리).
fn astm_cell(nm: Option<f64>) -> Cell {
    match nm.and_then(astm_grain_number) {
        Some(g) => nf(g, NumFmt::Fixed(1)),
        None => Cell::text("-"),
    }
}

/// void 종류 글자: 계면 void / 주변 pore / 모름(이전 자료).
pub(crate) fn void_kind_label(interface: Option<bool>) -> &'static str {
    match interface {
        Some(true) => "계면 void",
        Some(false) => "주변 pore",
        None => "-",
    }
}

/// void 수(찾지 않았으면 '-').
fn void_cell(v: Option<u64>) -> Cell {
    match v {
        Some(v) => int(v),
        None => Cell::text("-"),
    }
}

/// IVL(0~1, 소수 1자리 %). 없으면 "미산출".
fn ivl_cell(v: Option<f64>) -> Cell {
    match v {
        Some(v) if v.is_finite() => nf(v, NumFmt::Percent(1)),
        _ => Cell::text("미산출"),
    }
}

/// 묶음의 i번째 칸. 묶음이 없거나 그 값이 없으면 `missing`.
fn set_cell(s: &Option<Set>, i: usize, missing: &str) -> Cell {
    match s
        .as_ref()
        .and_then(|s| s.values.get(i).map(|&v| nf(v, s.fmt)))
    {
        Some(c) => c,
        None if missing.is_empty() => Cell::empty(),
        None => Cell::text(missing),
    }
}

fn yes(b: bool) -> Cell {
    Cell::text(if b { "예" } else { "아니오" })
}

/// 머리 행과 열 폭을 쓰고 머리 행을 고정한다.
fn header(sh: &mut Sheet, cols: &[(&str, f64)]) {
    let cells: Vec<Cell> = cols
        .iter()
        .map(|(h, _)| Cell::text(*h).header().wrap())
        .collect();
    for (i, (_, w)) in cols.iter().enumerate() {
        sh.set_col_width(i as u32, *w);
    }
    sh.append_row(cells);
    sh.freeze_rows(1);
}

/// 자동 필터를 건다(자료 행이 없어도 머리 행에 건다).
fn filter(sh: &mut Sheet, ncols: usize) {
    let last = sh.next_row().saturating_sub(1);
    if ncols > 0 {
        sh.autofilter(0, 0, last, (ncols - 1) as u32);
    }
}

fn sheet<'w>(wb: &'w mut Workbook, name: &str) -> Result<&'w mut Sheet, ReportError> {
    let i = wb.add_sheet(name).map_err(xe)?;
    wb.sheet_mut(i)
        .ok_or_else(|| ReportError::Xlsx(format!("시트 '{name}'를 만들지 못했습니다.")))
}

fn case_cell(c: Option<Case>) -> Cell {
    Cell::text(c.map(|c| c.label()).unwrap_or("-"))
}

/// Excel 보고서를 만든다.
pub(crate) fn render(p: &Prepared<'_>) -> Result<Vec<u8>, ReportError> {
    let mut wb = Workbook::new();
    wb.set_properties(&p.title(), &p.input.header.author);
    let mut truncated: Vec<String> = Vec::new();
    overview_sheet(p, &mut wb)?;
    condition_sheet(p, &mut wb)?;
    bond_condition_sheet(p, &mut wb)?;
    image_sheet(p, &mut wb)?;
    intercept_sheet(p, &mut wb, &mut truncated)?;
    grain_sheet(p, &mut wb, &mut truncated)?;
    bond_image_sheet(p, &mut wb)?;
    void_sheet(p, &mut wb, &mut truncated)?;
    excluded_sheet(p, &mut wb)?;
    outline_sheet(p, &mut wb, &mut truncated)?;
    settings_sheet(p, &mut wb)?;
    let sh = sheet(&mut wb, "부록")?;
    appendix_sheet(p, sh, &truncated);
    wb.to_bytes().map_err(xe)
}

/// 결과 요약: 한눈 요약 표와 같은 줄(조건·부위마다 한 줄).
fn overview_sheet(p: &Prepared<'_>, wb: &mut Workbook) -> Result<(), ReportError> {
    let conf = conf_label(p.compare.options.conf);
    let sh = sheet(wb, "결과 요약")?;
    let lo = format!("{conf} 하한 (nm)");
    let hi = format!("{conf} 상한 (nm)");
    let cols: Vec<(&str, f64)> = vec![
        ("시편", 16.0),
        ("분석", 24.0),
        ("조건", 16.0),
        ("부위", 9.0),
        ("장수", 7.0),
        ("값 없는 장수", 8.0),
        ("평균 절편 길이 (nm)", 12.0),
        (lo.as_str(), 12.0),
        (hi.as_str(), 12.0),
        ("ASTM 번호", 9.0),
        ("평균 ECD (nm)", 11.0),
        ("면적 가중 ECD (nm)", 15.0),
        ("BIF", 9.0),
        ("GPD", 9.0),
        ("계면 void 수", 8.0),
        ("주변 pore 수", 8.0),
        ("IVL", 9.0),
        ("IVL 잠정", 8.0),
        ("결과 설명", 80.0),
    ];
    header(sh, &cols);
    for cv in &p.conditions {
        let bond = (cv.analysis == AnalysisKind::Joint)
            .then(|| {
                p.compare
                    .bond
                    .iter()
                    .find(|b| b.case == cv.case)
                    .and_then(|b| b.conditions.iter().find(|c| c.condition == cv.condition))
            })
            .flatten();
        for &pos in cv.positions() {
            let c = p
                .compare
                .groups
                .iter()
                .find(|g| g.key.case == cv.case && g.key.position == pos)
                .and_then(|g| g.conditions.iter().find(|c| c.condition == cv.condition));
            let comb = c.and_then(|c| num::stat_set(&c.combined, Unit::Nm));
            let ecd = c.and_then(|c| num::stat_set(&c.ecd, Unit::Nm));
            let weighted = c.and_then(|c| num::stat_set(&c.area_weighted_ecd, Unit::Nm));
            let mut sentences: Vec<String> = c
                .map(|c| {
                    c.sentences
                        .iter()
                        .map(|s| status::screen_words(&s.text))
                        .collect()
                })
                .unwrap_or_default();
            let joint = cv.analysis == AnalysisKind::Joint;
            if joint
                && pos == Position::Upper
                && let Some(b) = bond
            {
                sentences.extend(b.sentences.iter().map(|s| status::screen_words(&s.text)));
            }
            let dash = || Cell::text("-");
            sh.append_row(vec![
                Cell::text(specimen_label(cv.case)),
                Cell::text(cv.analysis.numbered()),
                t(&cv.condition),
                Cell::text(part_label(pos)),
                int(cv.n_included as u64),
                int(cv.n_unmeasured as u64),
                set_cell(&comb, 0, "미산출"),
                set_cell(&comb, 1, ""),
                set_cell(&comb, 2, ""),
                astm_cell(c.and_then(|c| c.combined.mean)),
                set_cell(&ecd, 0, "미산출"),
                set_cell(&weighted, 0, "미산출"),
                match bond {
                    Some(b) => match b.bif.estimate {
                        Some(v) => nf(v, NumFmt::Percent(1)),
                        None => Cell::text("미산출"),
                    },
                    None => dash(),
                },
                match bond {
                    Some(b) => one(Unit::Ratio, b.gpd.estimate),
                    None => dash(),
                },
                if joint {
                    void_cell(cv.void_total)
                } else {
                    dash()
                },
                if joint {
                    void_cell(cv.pore_total)
                } else {
                    dash()
                },
                if joint { ivl_cell(cv.ivl()) } else { dash() },
                if joint {
                    yes(cv.ivl_provisional)
                } else {
                    dash()
                },
                t(&sentences.join(" ")).wrap(),
            ]);
        }
    }
    filter(sh, cols.len());
    Ok(())
}

fn condition_sheet(p: &Prepared<'_>, wb: &mut Workbook) -> Result<(), ReportError> {
    let conf = conf_label(p.compare.options.conf);
    let sh = sheet(wb, "조건 요약")?;
    let lo = format!("{conf} 하한 (nm)");
    let hi = format!("{conf} 상한 (nm)");
    let cols: Vec<(String, f64)> = vec![
        ("CASE".into(), 9.0),
        ("시편".into(), 16.0),
        ("부위".into(), 10.0),
        ("조건".into(), 18.0),
        ("기준".into(), 7.0),
        ("기준 조건".into(), 14.0),
        ("이미지 수".into(), 9.0),
        ("뺀 이미지 수".into(), 9.0),
        ("미산출 이미지 수".into(), 9.0),
        ("die 수".into(), 8.0),
        ("평균 절편 길이 (nm)".into(), 12.0),
        (lo.clone(), 12.0),
        (hi.clone(), 12.0),
        ("추정 정밀도 반폭 (nm)".into(), 12.0),
        ("상대 정확도".into(), 10.0),
        ("die 더 필요".into(), 9.0),
        ("ASTM 번호".into(), 9.0),
        ("가로 평균 (nm)".into(), 11.0),
        ("가로 하한 (nm)".into(), 11.0),
        ("가로 상한 (nm)".into(), 11.0),
        ("세로 평균 (nm)".into(), 11.0),
        ("세로 하한 (nm)".into(), 11.0),
        ("세로 상한 (nm)".into(), 11.0),
        ("세로/가로".into(), 9.0),
        ("세로/가로 하한".into(), 9.0),
        ("세로/가로 상한".into(), 9.0),
        ("평균 ECD (nm)".into(), 11.0),
        ("ECD 하한 (nm)".into(), 11.0),
        ("ECD 상한 (nm)".into(), 11.0),
        ("면적 가중 ECD (nm)".into(), 15.0),
        ("면적 가중 ECD 하한 (nm)".into(), 14.0),
        ("면적 가중 ECD 상한 (nm)".into(), 14.0),
        ("면적 가중 ECD 산출 Die 수".into(), 14.0),
        ("grain 수 합".into(), 10.0),
        ("절편 수 합".into(), 10.0),
        ("손으로 고친 이미지 수".into(), 10.0),
        ("픽셀 크기 다른 이미지 수".into(), 10.0),
        ("기준 대비 차이 (nm)".into(), 12.0),
        ("차이 하한 (nm)".into(), 12.0),
        ("차이 상한 (nm)".into(), 12.0),
        ("차이 반폭 (nm)".into(), 12.0),
        ("차이 신뢰구간이 0 포함".into(), 10.0),
        ("변화율 (참고)".into(), 10.0),
        ("가로 차이 (nm)".into(), 11.0),
        ("가로 차이 하한 (nm)".into(), 11.0),
        ("가로 차이 상한 (nm)".into(), 11.0),
        ("세로 차이 (nm)".into(), 11.0),
        ("세로 차이 하한 (nm)".into(), 11.0),
        ("세로 차이 상한 (nm)".into(), 11.0),
        ("평균 ECD 차이 (nm)".into(), 11.0),
        ("ECD 차이 하한 (nm)".into(), 11.0),
        ("ECD 차이 상한 (nm)".into(), 11.0),
        ("면적 가중 ECD 차이 (nm)".into(), 15.0),
        ("면적 가중 ECD 차이 하한 (nm)".into(), 15.0),
        ("면적 가중 ECD 차이 상한 (nm)".into(), 15.0),
        ("결과 설명".into(), 80.0),
    ];
    let refs: Vec<(&str, f64)> = cols.iter().map(|(a, b)| (a.as_str(), *b)).collect();
    header(sh, &refs);
    for g in &p.compare.groups {
        let ref_name = match g.reference.state {
            ReferenceState::Global | ReferenceState::GroupChoice => {
                g.reference.condition.clone().unwrap_or_default()
            }
            ReferenceState::SingleCondition => "(조건 하나)".into(),
            ReferenceState::NeedsChoice => "(없음)".into(),
        };
        for c in &g.conditions {
            let comb = num::stat_set(&c.combined, Unit::Nm);
            let hs = num::stat_set(&c.horizontal, Unit::Nm);
            let vs = num::stat_set(&c.vertical, Unit::Nm);
            let asp = num::stat_set(&c.aspect, Unit::Ratio);
            let ecd = num::stat_set(&c.ecd, Unit::Nm);
            let weighted = num::stat_set(&c.area_weighted_ecd, Unit::Nm);
            let cmp = g.comparisons.iter().find(|x| x.condition == c.condition);
            let d = cmp.and_then(|x| num::diff_set(&x.combined, Unit::Nm));
            let dh = cmp.and_then(|x| num::diff_set(&x.horizontal, Unit::Nm));
            let dv = cmp.and_then(|x| num::diff_set(&x.vertical, Unit::Nm));
            let de = cmp.and_then(|x| num::diff_set(&x.ecd, Unit::Nm));
            let dw = cmp.and_then(|x| num::diff_set(&x.area_weighted_ecd, Unit::Nm));
            let ci_missing = if c.combined.status == StatStatus::SingleImage {
                "산출 불가"
            } else {
                ""
            };
            let mut sentences: Vec<String> = c
                .sentences
                .iter()
                .map(|s| status::screen_words(&s.text))
                .collect();
            if let Some(x) = cmp {
                sentences.extend(x.sentences.iter().map(|s| status::screen_words(&s.text)));
            }
            let row = vec![
                Cell::text(g.key.case.label()),
                Cell::text(specimen_label(g.key.case)),
                Cell::text(part_label(g.key.position)),
                t(&c.condition),
                Cell::text(if c.is_reference { "기준" } else { "" }),
                t(&ref_name),
                int(c.n_images as u64),
                int(c.n_excluded as u64),
                int(c.n_missing as u64),
                int(c.combined.n as u64),
                set_cell(&comb, 0, "미산출"),
                set_cell(&comb, 1, ci_missing),
                set_cell(&comb, 2, ci_missing),
                set_cell(&comb, 3, ci_missing),
                match c.combined.rel_precision {
                    Some(r) => nf(r, NumFmt::Percent(1)),
                    None => Cell::empty(),
                },
                yes(c.combined.needs_more_dies),
                astm_cell(c.combined.mean),
                set_cell(&hs, 0, "미산출"),
                set_cell(&hs, 1, ""),
                set_cell(&hs, 2, ""),
                set_cell(&vs, 0, "미산출"),
                set_cell(&vs, 1, ""),
                set_cell(&vs, 2, ""),
                set_cell(&asp, 0, "미산출"),
                set_cell(&asp, 1, ""),
                set_cell(&asp, 2, ""),
                set_cell(&ecd, 0, "미산출"),
                set_cell(&ecd, 1, ""),
                set_cell(&ecd, 2, ""),
                set_cell(&weighted, 0, "미산출"),
                set_cell(&weighted, 1, ""),
                set_cell(&weighted, 2, ""),
                int(c.area_weighted_ecd.n as u64),
                int(c.grain_count),
                n(c.intercept_count),
                int(c.n_manual_edit as u64),
                int(c.n_pixel_vs_group as u64),
                set_cell(&d, 0, ""),
                set_cell(&d, 1, ""),
                set_cell(&d, 2, ""),
                set_cell(&d, 3, ""),
                match cmp.and_then(|x| x.combined.contains_zero) {
                    Some(b) => yes(b),
                    None => Cell::empty(),
                },
                match cmp.and_then(|x| x.combined.rel_change) {
                    Some(r) => nf(r, NumFmt::Percent(1)),
                    None => Cell::empty(),
                },
                set_cell(&dh, 0, ""),
                set_cell(&dh, 1, ""),
                set_cell(&dh, 2, ""),
                set_cell(&dv, 0, ""),
                set_cell(&dv, 1, ""),
                set_cell(&dv, 2, ""),
                set_cell(&de, 0, ""),
                set_cell(&de, 1, ""),
                set_cell(&de, 2, ""),
                set_cell(&dw, 0, ""),
                set_cell(&dw, 1, ""),
                set_cell(&dw, 2, ""),
                t(&sentences.join(" ")).wrap(),
            ];
            sh.append_row(row);
        }
    }
    filter(sh, cols.len());
    Ok(())
}

fn bond_status(s: BondStatus) -> &'static str {
    match s {
        BondStatus::NoDies => "계산에 들어간 이미지 없음",
        BondStatus::NoOverlap => "겹침 구간 없음",
        BondStatus::NoStraddlers => "걸친 grain 없음(미산출)",
        BondStatus::NoEcd => "평균 ECD 없음(미산출)",
        BondStatus::FewDies => "유효 die 3개 미만",
        BondStatus::LeaveOneOutUndefined => "신뢰구간 낼 수 없음",
        BondStatus::Ok => "",
    }
}

fn bond_condition_sheet(p: &Prepared<'_>, wb: &mut Workbook) -> Result<(), ReportError> {
    let conf = conf_label(p.compare.options.conf);
    let sh = sheet(wb, "접합면 지표(조건)")?;
    let blo = format!("BIF {conf} 하한");
    let bhi = format!("BIF {conf} 상한");
    let glo = format!("GPD {conf} 하한");
    let ghi = format!("GPD {conf} 상한");
    let cols: Vec<(&str, f64)> = vec![
        ("CASE", 8.0),
        ("시편", 16.0),
        ("조건", 16.0),
        ("기준", 7.0),
        ("이미지 수", 9.0),
        ("뺀 이미지 수", 9.0),
        ("BIF", 9.0),
        (blo.as_str(), 10.0),
        (bhi.as_str(), 10.0),
        ("BIF 반폭", 9.0),
        ("BIF 유효 die 수", 9.0),
        ("BIF 상태", 14.0),
        ("GPD", 9.0),
        (glo.as_str(), 10.0),
        (ghi.as_str(), 10.0),
        ("GPD 반폭", 9.0),
        ("GPD 상태", 14.0),
        ("계면 void 수", 8.0),
        ("주변 pore 수", 8.0),
        ("IVL", 9.0),
        ("IVL (의심 포함)", 9.0),
        ("IVL 잠정", 8.0),
        ("접합선 자동", 8.0),
        ("접합선 미확인 후보", 8.0),
        ("접합선 자동 후보 확인", 8.0),
        ("접합선 직접 위치 수정", 8.0),
        ("접합선 검토", 30.0),
        ("자동 가운데 출처 기록 없음", 9.0),
        ("걸친 grain 수", 9.0),
        ("걸친 grain이 있는 die 수", 9.0),
        ("걸친 grain 평균 깊이 (nm)", 12.0),
        ("위 pad 평균 ECD (nm)", 11.0),
        ("아래 pad 평균 ECD (nm)", 11.0),
        ("기준 대비 BIF 차이", 10.0),
        ("BIF 차이 하한", 10.0),
        ("BIF 차이 상한", 10.0),
        ("기준 대비 GPD 차이", 10.0),
        ("GPD 차이 하한", 10.0),
        ("GPD 차이 상한", 10.0),
        ("정확도", 14.0),
        ("결과 설명", 80.0),
    ];
    header(sh, &cols);
    for b in &p.compare.bond {
        for c in &b.conditions {
            let bif = num::est_set(c.bif.estimate, c.bif.ci.as_ref(), Unit::Percent);
            let gpd = num::est_set(c.gpd.estimate, c.gpd.ci.as_ref(), Unit::Ratio);
            let cmp = b.comparisons.iter().find(|x| x.condition == c.condition);
            let bd =
                cmp.and_then(|x| num::est_set(x.bif.diff, x.bif.ci.as_ref(), Unit::PercentPoint));
            let gd = cmp.and_then(|x| num::est_set(x.gpd.diff, x.gpd.ci.as_ref(), Unit::Ratio));
            let mut sentences: Vec<String> = c
                .sentences
                .iter()
                .map(|s| status::screen_words(&s.text))
                .collect();
            if let Some(x) = cmp {
                sentences.extend(x.sentences.iter().map(|s| status::screen_words(&s.text)));
            }
            let cv = p.conditions.iter().find(|v| {
                v.case == b.case && v.analysis == AnalysisKind::Joint && v.condition == c.condition
            });
            let voids = cv.and_then(|v| v.void_total);
            sh.append_row(vec![
                Cell::text(b.case.label()),
                Cell::text(specimen_label(b.case)),
                t(&c.condition),
                Cell::text(if c.is_reference { "기준" } else { "" }),
                int(c.n_images as u64),
                int(c.n_excluded as u64),
                set_cell(&bif, 0, "미산출"),
                set_cell(&bif, 1, ""),
                set_cell(&bif, 2, ""),
                set_cell(&bif, 3, ""),
                int(c.bif.n_dies as u64),
                Cell::text(bond_status(c.bif.status)),
                set_cell(&gpd, 0, "미산출"),
                set_cell(&gpd, 1, ""),
                set_cell(&gpd, 2, ""),
                set_cell(&gpd, 3, ""),
                Cell::text(bond_status(c.gpd.status)),
                void_cell(voids),
                void_cell(cv.and_then(|v| v.pore_total)),
                ivl_cell(cv.and_then(|v| v.ivl())),
                ivl_cell(cv.and_then(|v| v.ivl_with_suspected())),
                yes(cv.is_none_or(|v| v.ivl_provisional)),
                int(c.line_counts.auto as u64),
                int(c.line_counts.candidate as u64),
                int(c.line_counts.confirmed as u64),
                int(c.line_counts.manual as u64),
                t(&p.unreviewed_text(c)
                    .unwrap_or_else(|| "미확인 없음".to_string()))
                .wrap(),
                int(p.unknown_lines(c) as u64),
                int(c.straddle_grain_count),
                int(c.n_dies_straddling as u64),
                one(Unit::Nm, c.mean_depth_nm),
                one(Unit::Nm, c.upper_mean_ecd_nm),
                one(Unit::Nm, c.lower_mean_ecd_nm),
                set_cell(&bd, 0, ""),
                set_cell(&bd, 1, ""),
                set_cell(&bd, 2, ""),
                set_cell(&gd, 0, ""),
                set_cell(&gd, 1, ""),
                set_cell(&gd, 2, ""),
                Cell::text("확인하지 않은 값"),
                t(&sentences.join(" ")).wrap(),
            ]);
        }
    }
    filter(sh, cols.len());
    Ok(())
}

fn tilt_label(im: &ImageRecord) -> String {
    match im.tilt_correction {
        TiltCorrection::NotApplied => "장비 보정 없음".into(),
        TiltCorrection::Applied { angle_deg } => {
            format!("장비 보정 있음({}°)", num::short(angle_deg))
        }
        TiltCorrection::AppliedByUser => "장비가 이미 보정함".into(),
        TiltCorrection::Unknown => "장비 보정 여부 미확인".into(),
    }
}

/// 픽셀 크기 칸: 0이나 비유한 값은 없는 값이라 '-'로 적는다.
fn pixel_cell(v: f64) -> Cell {
    if v.is_finite() && v > 0.0 {
        n(v)
    } else {
        Cell::text("-")
    }
}

fn opt_f(v: Option<f64>, scale: f64) -> Cell {
    match v {
        Some(v) if v.is_finite() => n(v * scale),
        _ => Cell::empty(),
    }
}

fn image_sheet(p: &Prepared<'_>, wb: &mut Workbook) -> Result<(), ReportError> {
    let bond_img = bond_by_image(p);
    let sh = sheet(wb, "이미지별")?;
    let cols: &[(&str, f64)] = &[
        ("#", 5.0),
        ("이미지 id", 14.0),
        ("파일 이름", 22.0),
        ("폴더", 16.0),
        ("조건", 14.0),
        ("CASE", 8.0),
        ("시편", 16.0),
        ("분석", 22.0),
        ("부위", 8.0),
        ("계산에 들어감", 8.0),
        ("평균 절편 합친 값 (nm)", 12.0),
        ("ASTM 번호", 9.0),
        ("평균 ECD (nm)", 11.0),
        ("면적 가중 ECD (nm)", 15.0),
        ("grain 수", 8.0),
        ("BIF", 9.0),
        ("GPD", 9.0),
        ("계면 void 수", 8.0),
        ("주변 pore 수", 8.0),
        ("void 검토 범위", 9.0),
        ("IVL", 9.0),
        ("IVL (의심 포함)", 9.0),
        ("IVL 잠정", 8.0),
        ("평균 절편 가로 (nm)", 12.0),
        ("평균 절편 세로 (nm)", 12.0),
        ("세로/가로", 9.0),
        ("가로 절편 수", 9.0),
        ("세로 절편 수", 9.0),
        ("가로 구간 길이 합 (nm)", 12.0),
        ("세로 구간 길이 합 (nm)", 12.0),
        ("뺀 사유", 18.0),
        ("뺀 설명", 18.0),
        ("뺀 시각", 16.0),
        ("분석 영역", 12.0),
        ("Cu 내부를 자른 변 수", 9.0),
        ("접합선", 10.0),
        ("확인 기록", 24.0),
        ("CASE 판별", 10.0),
        ("촬영 시각", 18.0),
        ("장비", 14.0),
        ("빔", 8.0),
        ("빔 전압 (kV)", 9.0),
        ("빔 전류 (pA)", 9.0),
        ("스테이지 기울기 (°)", 10.0),
        ("스테이지 기울기 원문 (단위 잠정)", 22.0),
        ("스캔 회전 (°)", 9.0),
        ("장비 보정", 14.0),
        ("장비 보정 출처", 18.0),
        ("세로 보정 근거", 30.0),
        ("관찰각 (°)", 10.0),
        ("관찰각 출처", 10.0),
        ("목표 세로 배율", 12.0),
        ("장비 세로 배율", 12.0),
        ("세로 보정 배율", 12.0),
        ("장비 정보 픽셀 가로 (nm/px)", 10.0),
        ("장비 정보 픽셀 세로 (nm/px)", 10.0),
        ("세로 보정 전 픽셀 (nm/px)", 10.0),
        ("픽셀 가로 (nm/px)", 10.0),
        ("픽셀 세로 (nm/px, 보정 포함)", 12.0),
        ("픽셀 크기 출처", 10.0),
        ("픽셀 크기 원문·입력 출처", 22.0),
        ("원본 형식", 14.0),
        ("원본 가로 (px)", 9.0),
        ("원본 세로 (px)", 9.0),
        ("원본 비트", 7.0),
        ("16비트→8비트 창", 12.0),
        ("TIFF 쪽 수", 7.0),
        ("첫 쪽만 분석", 8.0),
        ("데이터 바 (px)", 8.0),
        ("같은 파일", 16.0),
    ];
    header(sh, cols);
    let all: Vec<&ImageRecord> = p
        .analyzed
        .iter()
        .chain(p.unanalyzed.iter())
        .copied()
        .collect();
    for (i, im) in all.iter().enumerate() {
        let c = &im.capture;
        let s = &im.source;
        let x = im.exclusion.as_ref();
        let unanalyzed = im.is_unanalyzed();
        let joint = im.analysis == AnalysisKind::Joint && !unanalyzed;
        let (bif, gpd) = bond_img.get(&im.id).copied().unwrap_or_default();
        let bond = im.bond.as_ref();
        let tail = |mut row: Vec<Cell>| -> Vec<Cell> {
            row.extend([
                t(x.map(|x| x.reason_text()).unwrap_or(if unanalyzed {
                    "분석하지 않음"
                } else {
                    ""
                })),
                t(x.map(|x| x.note.as_str()).unwrap_or("")),
                t(x.map(|x| x.at.as_str()).unwrap_or("")),
                Cell::text(if unanalyzed { "-" } else { im.region().label() }),
                int(im.cut_edges.len() as u64),
                Cell::text(im.line_label()),
                t(&im.review_note),
                Cell::text(match im.case_source {
                    CaseSource::Auto => "자동",
                    CaseSource::User => "사용자가 정함",
                }),
                t(c.acquired_at.as_deref().unwrap_or("")),
                t(c.instrument.as_deref().unwrap_or("")),
                t(c.beam.as_deref().unwrap_or("")),
                opt_f(c.voltage_v, 1e-3),
                opt_f(c.current_a, 1e12),
                opt_f(c.stage_tilt_deg, 1.0),
                t(c.stage_tilt_raw.as_deref().unwrap_or("")),
                opt_f(c.scan_rotation_deg, 1.0),
                if unanalyzed {
                    Cell::text("-")
                } else {
                    t(&tilt_label(im))
                },
                t(&im.tilt_source),
                t(&im.tilt_basis),
                opt_f(im.view_angle_deg, 1.0),
                t(&im.view_angle_source),
                opt_f(im.vertical_target, 1.0),
                opt_f(im.vertical_device, 1.0),
                n(im.vertical_scale),
                opt_f(im.pixel_recorded_w_nm, 1.0),
                opt_f(im.pixel_recorded_h_nm, 1.0),
                opt_f(im.pixel_base_nm, 1.0),
                pixel_cell(im.pixel_w_nm),
                pixel_cell(im.pixel_h_nm),
                Cell::text(match im.pixel_source {
                    PixelSource::Metadata => "장비 정보",
                    PixelSource::User { .. } => "사용자 입력",
                }),
                match &im.pixel_source {
                    PixelSource::User { note } => t(note),
                    PixelSource::Metadata => t(&im.pixel_note),
                },
                t(&s.format_label()),
                int(u64::from(s.width)),
                int(u64::from(s.height)),
                int(u64::from(s.bits)),
                match s.converted_window {
                    Some((a, b)) => Cell::text(format!("{}~{}%", num::short(a), num::short(b))),
                    None => Cell::empty(),
                },
                int(u64::from(s.pages)),
                yes(s.pages > 1),
                int(u64::from(s.databar_px)),
                t(s.duplicate_of.as_deref().unwrap_or("")),
            ]);
            row
        };
        let head = |pos: &str| -> Vec<Cell> {
            vec![
                int(i as u64 + 1),
                t(&im.id),
                t(&im.file_name),
                t(&im.folder),
                t(&im.condition),
                case_cell(im.case),
                Cell::text(im.case.map(specimen_label).unwrap_or("-")),
                Cell::text(if unanalyzed {
                    "-"
                } else {
                    im.analysis.numbered()
                }),
                Cell::text(pos.to_string()),
                yes(im.is_included()),
            ]
        };
        let bond_cells = || -> Vec<Cell> {
            if joint {
                vec![
                    match bif {
                        Some(v) => nf(v, NumFmt::Percent(1)),
                        None => Cell::text("미산출"),
                    },
                    one(Unit::Ratio, gpd),
                    void_cell(bond.and_then(|b| b.void_count)),
                    void_cell(bond.and_then(|b| b.pore_count)),
                    match bond.and_then(|b| b.void_coverage) {
                        Some(v) => nf(v, NumFmt::Percent(1)),
                        None => Cell::text("-"),
                    },
                    ivl_cell(bond.and_then(|b| b.ivl())),
                    ivl_cell(bond.and_then(|b| b.ivl_with_suspected())),
                    yes(bond.is_none_or(|b| b.ivl_provisional())),
                ]
            } else {
                (0..8).map(|_| Cell::text("-")).collect()
            }
        };
        if im.parts.is_empty() {
            let mut row = head("-");
            row.extend((0..5).map(|_| Cell::empty()));
            row.extend(bond_cells());
            row.extend((0..7).map(|_| Cell::empty()));
            sh.append_row(tail(row));
            continue;
        }
        for part in &im.parts {
            let mut row = head(part_label(part.position));
            let aspect = match (part.vertical_nm, part.horizontal_nm) {
                (Some(v), Some(h)) if h > 0.0 => Some(v / h),
                _ => None,
            };
            row.extend([
                one(Unit::Nm, part.combined_nm),
                astm_cell(part.combined_nm),
                one(Unit::Nm, part.mean_ecd_nm),
                one(Unit::Nm, part.area_weighted_ecd_nm),
                int(part.grain_count),
            ]);
            row.extend(bond_cells());
            row.extend([
                one(Unit::Nm, part.horizontal_nm),
                one(Unit::Nm, part.vertical_nm),
                one(Unit::Ratio, aspect),
                n(part.h_intercepts),
                n(part.v_intercepts),
                n(part.h_length_nm),
                n(part.v_length_nm),
            ]);
            sh.append_row(tail(row));
        }
    }
    filter(sh, cols.len());
    Ok(())
}

// 이 아래 두 시트(절편 길이, grain별 ECD)는 원자료다.
fn intercept_sheet(
    p: &Prepared<'_>,
    wb: &mut Workbook,
    truncated: &mut Vec<String>,
) -> Result<(), ReportError> {
    let sh = sheet(wb, "절편 길이")?;
    let cols: &[(&str, f64)] = &[
        ("이미지 id", 14.0),
        ("파일 이름", 22.0),
        ("조건", 14.0),
        ("CASE", 8.0),
        ("부위", 8.0),
        ("방향", 6.0),
        ("시험선 번호", 9.0),
        ("절편 길이 (nm)", 12.0),
        ("무게 (½ 절편은 0.5)", 10.0),
        ("비교에서 뺌", 8.0),
    ];
    header(sh, cols);
    let mut rows = 0usize;
    let total: usize = p
        .analyzed
        .iter()
        .flat_map(|i| i.parts.iter())
        .map(|pt| pt.intercepts.len())
        .sum();
    'outer: for im in &p.analyzed {
        for part in &im.parts {
            for r in &part.intercepts {
                if rows >= XLSX_MAX_DATA_ROWS {
                    break 'outer;
                }
                rows += 1;
                sh.append_row(vec![
                    t(&im.id),
                    t(&im.file_name),
                    t(&im.condition),
                    case_cell(im.case),
                    Cell::text(part_label(part.position)),
                    Cell::text(r.direction.label()),
                    int(u64::from(r.line)),
                    n(r.length_nm),
                    n(r.weight),
                    yes(im.exclusion.is_some()),
                ]);
            }
        }
    }
    if rows < total {
        truncated.push(format!(
            "'절편 길이' 시트는 Excel 행 한도 때문에 {total}개 가운데 앞 {rows}개만 담았습니다."
        ));
    }
    filter(sh, cols.len());
    Ok(())
}

fn grain_sheet(
    p: &Prepared<'_>,
    wb: &mut Workbook,
    truncated: &mut Vec<String>,
) -> Result<(), ReportError> {
    let sh = sheet(wb, "grain별 ECD")?;
    let cols: &[(&str, f64)] = &[
        ("이미지 id", 14.0),
        ("파일 이름", 22.0),
        ("조건", 14.0),
        ("CASE", 8.0),
        ("부위", 8.0),
        ("grain 번호", 9.0),
        ("넓이 (nm²)", 12.0),
        ("ECD (nm)", 10.0),
        ("면적 비중", 12.0),
        ("가중 기여분 (nm)", 13.0),
        ("잘림 (분포·평균에서 뺌)", 10.0),
        ("비교에서 뺌", 8.0),
    ];
    header(sh, cols);
    let mut rows = 0usize;
    let total: usize = p
        .analyzed
        .iter()
        .flat_map(|i| i.parts.iter())
        .map(|pt| pt.grains.len())
        .sum();
    'outer: for im in &p.analyzed {
        for part in &im.parts {
            let area: f64 = part.grains.iter().filter(|g| !g.cut).map(|g| g.area_nm2).sum();
            for g in &part.grains {
                if rows >= XLSX_MAX_DATA_ROWS {
                    break 'outer;
                }
                rows += 1;
                let weight = (!g.cut && area > 0.0 && area.is_finite()).then(|| g.area_nm2 / area);
                sh.append_row(vec![
                    t(&im.id),
                    t(&im.file_name),
                    t(&im.condition),
                    case_cell(im.case),
                    Cell::text(part_label(part.position)),
                    int(u64::from(g.label)),
                    n(g.area_nm2),
                    n(g.ecd_nm),
                    weight.map_or_else(Cell::empty, |w| nf(w, NumFmt::Percent(3))),
                    opt_f(weight, g.ecd_nm),
                    yes(g.cut),
                    yes(im.exclusion.is_some()),
                ]);
            }
        }
    }
    if rows < total {
        truncated.push(format!(
            "'grain별 ECD' 시트는 Excel 행 한도 때문에 {total}개 가운데 앞 {rows}개만 담았습니다."
        ));
    }
    filter(sh, cols.len());
    Ok(())
}

fn bond_image_sheet(p: &Prepared<'_>, wb: &mut Workbook) -> Result<(), ReportError> {
    let sh = sheet(wb, "접합면 지표(이미지)")?;
    let cols: &[(&str, f64)] = &[
        ("이미지 id", 14.0),
        ("파일 이름", 22.0),
        ("조건", 14.0),
        ("CASE", 8.0),
        ("계산에 들어감", 8.0),
        ("뺀 사유", 14.0),
        ("접합선", 14.0),
        ("접합선 검출", 14.0),
        ("접합선 검토", 12.0),
        ("확인 기록", 24.0),
        ("BIF", 9.0),
        ("GPD", 9.0),
        ("계면 void 수", 8.0),
        ("주변 pore 수", 8.0),
        ("IVL", 9.0),
        ("IVL (의심 포함)", 9.0),
        ("void가 놓인 접합선 길이 (nm)", 12.0),
        ("다리 길이 합 (nm)", 11.0),
        ("겹침 길이 (nm)", 11.0),
        ("걸친 grain 수", 9.0),
        ("걸친 grain 평균 깊이 (nm)", 12.0),
        ("위 pad 평균 ECD (nm)", 11.0),
        ("아래 pad 평균 ECD (nm)", 11.0),
        ("쓴 최소 다리 폭 (nm)", 11.0),
    ];
    header(sh, cols);
    for b in &p.compare.bond {
        for c in &b.conditions {
            for r in &c.images {
                let file = p.name_of(&r.image_id);
                let im = p.analyzed.iter().find(|i| i.id == r.image_id);
                let rec = im.and_then(|i| i.bond.as_ref());
                // 출처 기록이 없는 옛 자료는 자동으로 세지만 여기에는 기록 없음으로 적는다.
                let known = im.and_then(|i| i.line_source());
                let line = |f: fn(pg_compare::BondLineSource) -> &'static str| {
                    Cell::text(known.map_or("출처 기록 없음", f))
                };
                sh.append_row(vec![
                    t(&r.image_id),
                    t(&file),
                    t(&c.condition),
                    Cell::text(b.case.label()),
                    yes(r.included),
                    t(r.exclusion.as_deref().unwrap_or("")),
                    line(pg_compare::BondLineSource::label),
                    line(pg_compare::BondLineSource::detection_label),
                    line(pg_compare::BondLineSource::review_label),
                    t(im.map(|i| i.review_note.as_str()).unwrap_or("")),
                    match r.bif {
                        Some(v) => nf(v, NumFmt::Percent(1)),
                        None => Cell::text("미산출"),
                    },
                    one(
                        Unit::Ratio,
                        image_gpd(r.mean_depth_nm, r.upper_mean_ecd_nm, r.lower_mean_ecd_nm),
                    ),
                    void_cell(rec.and_then(|b| b.void_count)),
                    void_cell(rec.and_then(|b| b.pore_count)),
                    ivl_cell(rec.and_then(|b| b.ivl())),
                    ivl_cell(rec.and_then(|b| b.ivl_with_suspected())),
                    opt_f(rec.and_then(|b| b.void_length_nm), 1.0),
                    n(r.bridge_length_nm),
                    n(r.overlap_length_nm),
                    int(r.depth_count),
                    one(Unit::Nm, r.mean_depth_nm),
                    one(Unit::Nm, r.upper_mean_ecd_nm),
                    one(Unit::Nm, r.lower_mean_ecd_nm),
                    opt_f(rec.map(|b| b.min_bridge_nm), 1.0),
                ]);
            }
        }
    }
    filter(sh, cols.len());
    Ok(())
}

/// void 목록: 분석 2 이미지의 void마다 한 줄(위치·폭·두께·넓이·등급).
fn void_sheet(
    p: &Prepared<'_>,
    wb: &mut Workbook,
    truncated: &mut Vec<String>,
) -> Result<(), ReportError> {
    let sh = sheet(wb, "void 목록")?;
    let cols: &[(&str, f64)] = &[
        ("이미지 id", 14.0),
        ("파일 이름", 22.0),
        ("조건", 14.0),
        ("CASE", 8.0),
        ("void 번호", 8.0),
        ("등급", 7.0),
        ("종류", 10.0),
        ("위치 (nm, 접합선 따라)", 12.0),
        ("폭 (nm, 접합선 방향)", 12.0),
        ("두께 (nm, 접합선에 수직)", 12.0),
        ("넓이 (nm²)", 12.0),
        ("비교에서 뺌", 8.0),
    ];
    header(sh, cols);
    let mut rows = 0usize;
    let total: usize = p
        .analyzed
        .iter()
        .filter_map(|i| i.bond.as_ref())
        .map(|b| b.voids.len())
        .sum();
    'outer: for im in &p.analyzed {
        let Some(b) = im.bond.as_ref() else { continue };
        for (k, v) in b.voids.iter().enumerate() {
            if rows >= XLSX_MAX_DATA_ROWS {
                break 'outer;
            }
            rows += 1;
            sh.append_row(vec![
                t(&im.id),
                t(&im.file_name),
                t(&im.condition),
                case_cell(im.case),
                int(k as u64 + 1),
                Cell::text(v.grade.label()),
                Cell::text(void_kind_label(v.interface)),
                n(v.x_center_nm),
                n(v.width_nm),
                n(v.thickness_nm),
                n(v.area_nm2),
                yes(im.exclusion.is_some()),
            ]);
        }
    }
    if rows < total {
        truncated.push(format!(
            "'void 목록' 시트는 Excel 행 한도 때문에 {total}개 가운데 앞 {rows}개만 담았습니다."
        ));
    }
    filter(sh, cols.len());
    Ok(())
}

fn excluded_sheet(p: &Prepared<'_>, wb: &mut Workbook) -> Result<(), ReportError> {
    let sh = sheet(wb, "제외 이미지")?;
    let cols: &[(&str, f64)] = &[
        ("이미지 id", 14.0),
        ("파일 이름", 22.0),
        ("폴더", 16.0),
        ("조건", 14.0),
        ("CASE", 8.0),
        ("종류", 14.0),
        ("사유 코드", 14.0),
        ("사유", 20.0),
        ("설명", 24.0),
        ("뺀 시각", 16.0),
        ("빔", 8.0),
        ("스테이지 기울기 (°)", 10.0),
        ("부위", 8.0),
        ("평균 절편 (nm, 계산에 넣지 않음)", 12.0),
        ("평균 ECD (nm, 계산에 넣지 않음)", 12.0),
        ("grain 수", 8.0),
    ];
    header(sh, cols);
    for im in p.excluded() {
        let x = im.exclusion.clone().unwrap_or_else(|| Exclusion {
            kind: ExclusionKind::Unsupported,
            reason_code: "no_case".into(),
            reason: "CASE를 정하지 못해 분석하지 않음".into(),
            ..Exclusion::default()
        });
        let parts: Vec<Option<&PartRecord>> = if im.parts.is_empty() {
            vec![None]
        } else {
            im.parts.iter().map(Some).collect()
        };
        for part in parts {
            sh.append_row(vec![
                t(&im.id),
                t(&im.file_name),
                t(&im.folder),
                t(&im.condition),
                case_cell(im.case),
                Cell::text(x.kind.label()),
                t(&x.reason_code),
                t(x.reason_text()),
                t(&x.note),
                t(&x.at),
                t(im.capture.beam.as_deref().unwrap_or("")),
                opt_f(im.capture.stage_tilt_deg, 1.0),
                Cell::text(part.map(|pt| part_label(pt.position)).unwrap_or("-")),
                match part {
                    Some(pt) => one(Unit::Nm, pt.combined_nm),
                    None => Cell::empty(),
                },
                match part {
                    Some(pt) => one(Unit::Nm, pt.mean_ecd_nm),
                    None => Cell::empty(),
                },
                match part {
                    Some(pt) => int(pt.grain_count),
                    None => Cell::empty(),
                },
            ]);
        }
    }
    filter(sh, cols.len());
    Ok(())
}

fn outline_sheet(
    p: &Prepared<'_>,
    wb: &mut Workbook,
    truncated: &mut Vec<String>,
) -> Result<(), ReportError> {
    let sh = sheet(wb, "윤곽·접합선")?;
    let cols: &[(&str, f64)] = &[
        ("이미지 id", 14.0),
        ("파일 이름", 22.0),
        ("조건", 14.0),
        ("분석 영역", 12.0),
        ("접합선", 10.0),
        ("종류", 14.0),
        ("점 번호", 7.0),
        ("x (px)", 9.0),
        ("y (px)", 9.0),
        ("Cu 내부를 자른 변(다음 점까지)", 12.0),
    ];
    header(sh, cols);
    let mut rows = 0usize;
    let mut cut = false;
    for im in &p.analyzed {
        let mut lists: Vec<(&str, Vec<[f64; 2]>)> = vec![("자동 ROI", im.outline_auto.clone())];
        if !im.outline_used.is_empty() {
            lists.push(("쓴 ROI", im.outline_used.clone()));
        }
        if let Some(l) = im.bond_line_auto {
            lists.push(("자동 접합선", l.to_vec()));
        }
        if let Some(l) = im.bond_line_used {
            lists.push(("쓴 접합선", l.to_vec()));
        }
        // 변 번호는 분석에 쓴 윤곽의 것이다.
        let cut_kind = if im.outline_used.is_empty() {
            "자동 ROI"
        } else {
            "쓴 ROI"
        };
        for (kind, pts) in lists {
            for (k, pt) in pts.iter().enumerate() {
                if rows >= XLSX_MAX_DATA_ROWS {
                    cut = true;
                    break;
                }
                rows += 1;
                sh.append_row(vec![
                    t(&im.id),
                    t(&im.file_name),
                    t(&im.condition),
                    Cell::text(im.region().label()),
                    Cell::text(im.line_label()),
                    Cell::text(kind),
                    int(k as u64),
                    n(pt[0]),
                    n(pt[1]),
                    yes(kind == cut_kind && im.cut_edges.contains(&k)),
                ]);
            }
        }
    }
    if cut {
        truncated.push("'윤곽·접합선' 시트는 Excel 행 한도 때문에 앞부분만 담았습니다.".into());
    }
    filter(sh, cols.len());
    Ok(())
}

fn setting_cell(v: Option<SettingValue>) -> Cell {
    match v {
        Some(SettingValue::EdgeMethod(m)) => Cell::text(m.label()),
        Some(SettingValue::Bool(b)) => Cell::text(if b { "켬" } else { "끔" }),
        Some(SettingValue::Int(i)) => int(u64::from(i)),
        Some(SettingValue::Num(x)) | Some(SettingValue::OptNum(Some(x))) => n(x),
        Some(SettingValue::OptNum(None)) => Cell::text("자동"),
        None => Cell::empty(),
    }
}

fn settings_sheet(p: &Prepared<'_>, wb: &mut Workbook) -> Result<(), ReportError> {
    let sh = sheet(wb, "설정")?;
    let cols: &[(&str, f64)] = &[
        ("CASE", 8.0),
        ("설정 이름표", 18.0),
        ("구분", 6.0),
        ("키", 20.0),
        ("이름", 18.0),
        ("설명", 60.0),
        ("쓴 값", 9.0),
        ("단위", 8.0),
        ("처음 값", 9.0),
        ("바뀜", 6.0),
        ("설정 지문", 34.0),
    ];
    header(sh, cols);
    for cv in &p.cases {
        let s = &cv.settings.settings;
        let fp = s.fingerprint();
        for info in Settings::describe() {
            let used = s.get(info.key);
            let changed = used.map(|v| v.display()) != Some(info.default.display());
            let c = Cell::text(if changed { "바꿈" } else { "" });
            sh.append_row(vec![
                Cell::text(cv.case.label()),
                t(&cv.version_label),
                Cell::text(if info.tier == Tier::Core {
                    "핵심"
                } else {
                    "고급"
                }),
                Cell::text(info.key),
                Cell::text(info.name),
                Cell::text(info.description).wrap(),
                setting_cell(used),
                Cell::text(info.unit),
                setting_cell(Some(info.default)),
                if changed { c.warn() } else { c },
                Cell::text(fp.clone()),
            ]);
        }
    }
    filter(sh, cols.len());
    Ok(())
}

/// 부록: 보고서 정보, 알림, 처리 기록, 값의 정의, 시트 안내, 숫자 규칙.
fn appendix_sheet(p: &Prepared<'_>, sh: &mut Sheet, truncated: &[String]) {
    let h = &p.input.header;
    sh.set_col_width(0, 24.0);
    sh.set_col_width(1, 100.0);
    sh.append_row(vec![Cell::text(fit(&p.title())).bold()]);
    sh.append_row(vec![]);
    let kv = |sh: &mut Sheet, k: &str, v: Cell| {
        sh.append_row(vec![Cell::text(k).bold(), v]);
    };
    kv(sh, "보고서를 만든 시각", t(&h.created_at));
    let (n_in, n_out) = p.counts();
    kv(sh, "분석한 이미지", int(n_in as u64));
    kv(sh, "뺀 이미지", int(n_out as u64));
    if !h.author.trim().is_empty() {
        kv(sh, "작성자", t(&h.author));
    }
    if !h.memo.trim().is_empty() {
        kv(sh, "메모", t(&h.memo).wrap());
    }
    kv(sh, "프로그램 버전", t(&h.program_version));
    sh.append_row(vec![]);
    let block = |sh: &mut Sheet, title: &str, lines: &[status::Line]| {
        sh.append_row(vec![Cell::text(title).header(), Cell::text("").header()]);
        for (w, s, ids) in lines {
            let mut s = s.clone();
            if !ids.is_empty() {
                let names: Vec<String> = ids.iter().map(|id| p.name_of(id)).collect();
                s.push_str(&format!(" 해당 이미지: {}", names.join(", ")));
            }
            let c = t(&s).wrap();
            sh.append_row(vec![
                Cell::text(if *w { "주의" } else { "" }),
                if *w { c.warn() } else { c },
            ]);
        }
        sh.append_row(vec![]);
    };
    let mut notes = status::result_lines(p);
    for s in truncated {
        notes.push((true, s.clone(), Vec::new()));
    }
    if notes.is_empty() {
        notes.push((false, "알릴 사항이 없습니다.".into(), Vec::new()));
    }
    block(sh, "알림", &notes);
    let records = status::record_lines(p);
    if !records.is_empty() {
        block(sh, "처리 기록", &records);
    }
    sh.append_row(vec![
        Cell::text("값의 정의").header(),
        Cell::text("").header(),
    ]);
    for (name, def) in crate::texts::VALUE_DEFINITIONS {
        sh.append_row(vec![Cell::text(*name).bold(), Cell::text(*def).wrap()]);
    }
    sh.append_row(vec![]);
    sh.append_row(vec![
        Cell::text("시트 안내").header(),
        Cell::text("").header(),
    ]);
    for (k, v) in [
        (
            "결과 요약",
            "조건·부위별 장수, 평균 절편 길이와 95% 신뢰구간, ASTM 번호, 개수 평균과 면적 가중 ECD, (분석 2) BIF·GPD·void 수·IVL",
        ),
        (
            "조건 요약",
            "비교 묶음(CASE·부위)과 조건마다 한 줄: 평균 절편 길이의 신뢰구간·추정 정밀도, 가로·세로, 기준 대비 차이",
        ),
        (
            "접합면 지표(조건)·(이미지)",
            "분석 2의 BIF·GPD(정확도를 확인하지 않은 값), void 수, IVL, 이미지별 재료",
        ),
        (
            "이미지별",
            "이미지·부위별 평균 절편, ASTM 번호, 개수 평균과 면적 가중 ECD, grain 수, BIF·GPD·void 수·IVL, 관찰각과 세로 보정 배율, 장비 정보와 처리 기록",
        ),
        ("절편 길이", "이미지·부위·방향·시험선마다 절편 길이(nm)"),
        (
            "grain별 ECD",
            "이미지·부위·grain 번호별 넓이, ECD, 잘림 여부, 면적 비중과 가중 기여분. 잘리지 않은 grain의 가중 기여분을 이미지·부위별로 더하면 면적 가중 ECD입니다.",
        ),
        (
            "void 목록",
            "분석 2 이미지의 void마다 위치·폭·두께(nm), 넓이(nm²), 등급(확정·의심)",
        ),
        ("제외 이미지", "뺀 이미지와 분석하지 않은 이미지의 사유"),
        (
            "윤곽·접합선",
            "자동 ROI와 고친 ROI, 자동·쓴 접합선의 점 좌표(분석 영상 화소)",
        ),
        ("설정", "CASE별 모든 설정값('고급' 포함)과 설명"),
    ] {
        sh.append_row(vec![Cell::text(k), Cell::text(v).wrap()]);
    }
    sh.append_row(vec![]);
    sh.append_row(vec![
        Cell::text("숫자"),
        Cell::text(crate::texts::NUMBER_RULES).wrap(),
    ]);
}
