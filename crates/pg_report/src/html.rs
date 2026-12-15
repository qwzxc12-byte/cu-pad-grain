//! HTML 보고서 한 파일. 스크립트와 외부 주소 없이 style 태그, data URI 그림, 인라인 SVG만 쓴다.
//!
//! 순서는 결과 먼저: 표지 → 한눈 요약 → CASE별 결과(조건 표·접합면 표·그래프) → 이미지별 결과 → grain 지도 →
//! 제외 이미지 → 부록(값의 정의, 분석 방법과 설정, 이미지별 장비 정보·처리 기록, 프로그램 버전).
//!
//! 조건 표의 행에는 `data-case`·`data-pos`·`data-cond`, 숫자 칸에는 `data-f`(값 이름)를 붙인다. 시험과
//! `tools/check_report.py`가 이 표시로 HTML 숫자와 Excel 숫자를 대조한다.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use pg_base::encode::base64_encode;
use pg_base::text::html_escape;
use pg_compare::format::{Unit, astm_grain_number, astm_text, conf_label, signed};
use pg_compare::{
    BondCondition, BondReport, BondStatus, Case, ConditionSummary, GroupReport, Position,
    ReferenceState, Sentence, StatStatus,
};
use pg_pipeline::{Settings, Tier};

use crate::ReportError;
use crate::figure::{JPEG_QUALITY, MAX_SIDE, encode_figure};
use crate::model::*;
use crate::num::{self, Set};
use crate::prepare::{ConditionView, Prepared};
use crate::svg::{
    HistSeries, HistogramChart, MeansChart, MeansSeries, ValueKind, chart_condition_means,
    chart_histograms,
};
use crate::{status, texts};

const CSS: &str = include_str!("report.css");

fn e(s: &str) -> String {
    html_escape(s)
}

fn case_desc(c: Case) -> &'static str {
    match c {
        Case::One => {
            "정면(90°) 관찰: 이온빔, 스테이지 기울기 52°로 찍은 이미지입니다. 가로·세로 길이를 그대로 씁니다."
        }
        Case::Two => {
            "FIB 단면의 세로 길이에 관찰각과 장비 보정을 반영했습니다. 사진별 관찰각과 실제 적용 배율은 이미지별 표에서 확인하세요."
        }
    }
}

fn group_id(case: Case, pos: Position) -> String {
    format!("g-{}-{}", case.code(), pos.code())
}

/// 비교 묶음 이름(화면과 같은 말): "분석 2 joint void + 결정 size · 위 pad".
fn group_title(pos: Position) -> String {
    format!(
        "{} · {}",
        AnalysisKind::of_position(pos).numbered(),
        part_label(pos)
    )
}

/// 시편까지 붙인 묶음 이름: "CASE 1 접합 pad · 위 pad".
fn group_short(case: Case, pos: Position) -> String {
    format!("{} · {}", specimen_label(case), part_label(pos))
}

fn td(text: &str) -> String {
    format!("<td>{}</td>", e(text))
}

fn tdn(f: &str, text: &str) -> String {
    format!("<td class=\"n\" data-f=\"{f}\">{}</td>", e(text))
}

fn th(text: &str) -> String {
    format!("<th scope=\"col\">{}</th>", e(text))
}

fn tag(kind: &str, text: &str) -> String {
    format!("<span class=\"tag {kind}\">{}</span>", e(text))
}

fn sentences_html(list: &[Sentence], out: &mut String) {
    for s in list {
        let _ = write!(
            out,
            "<p class=\"sent\" data-code=\"{}\">{}</p>",
            s.code,
            e(&status::screen_words(&s.text))
        );
    }
}

fn opt_text(set: &Option<Set>, i: usize) -> String {
    match set {
        Some(s) if i < s.texts.len() => s.text(i),
        Some(_) => "산출 불가".to_string(),
        None => "미산출".to_string(),
    }
}

fn range_text(set: &Option<Set>, unit: Unit) -> String {
    match set {
        Some(s) if s.texts.len() >= 3 => {
            num::with_unit(&format!("{}~{}", s.text(1), s.text(2)), unit)
        }
        Some(_) => "산출 불가".to_string(),
        None => "-".to_string(),
    }
}

/// ASTM 번호 글자(평균 절편 길이가 없으면 "-").
pub(crate) fn astm(nm: Option<f64>) -> String {
    astm_text(nm.and_then(astm_grain_number))
}

/// void 수 글자(찾지 않았으면 "-").
pub(crate) fn void_text(n: Option<u64>) -> String {
    n.map_or_else(|| "-".to_string(), |n| n.to_string())
}

/// 계면 void 수 글자에 주변 pore 수를 붙인다: "3 (주변 pore 2)". pore 수를 모르면 void 수만.
pub(crate) fn void_pore_text(voids: Option<u64>, pores: Option<u64>) -> String {
    match (voids, pores) {
        (Some(v), Some(p)) => format!("{v} (주변 pore {p})"),
        _ => void_text(voids),
    }
}

/// IVL 글자: "12.3%", 잠정이면 "12.3% (잠정)", 없으면 "미산출".
pub(crate) fn ivl_text(v: Option<f64>, provisional: bool) -> String {
    match v {
        Some(v) if v.is_finite() => {
            let t = num::with_unit(&num::one(Unit::Percent, v).text(0), Unit::Percent);
            if provisional {
                format!("{t} (잠정)")
            } else {
                t
            }
        }
        _ => "미산출".to_string(),
    }
}

/// 이미지 하나의 GPD(걸친 grain 평균 깊이 ÷ 위·아래 평균 ECD 중 큰 값).
pub(crate) fn image_gpd(depth: Option<f64>, upper: Option<f64>, lower: Option<f64>) -> Option<f64> {
    let d = depth?;
    let m = match (upper, lower) {
        (Some(a), Some(b)) => a.max(b),
        (Some(a), None) | (None, Some(a)) => a,
        (None, None) => return None,
    };
    (m > 0.0).then(|| d / m)
}

/// 이미지 id → (BIF, GPD). 접합면 지표 계산에 들어간 이미지만.
pub(crate) fn bond_by_image(p: &Prepared<'_>) -> BTreeMap<String, (Option<f64>, Option<f64>)> {
    let mut m = BTreeMap::new();
    for b in &p.compare.bond {
        for c in &b.conditions {
            for r in &c.images {
                m.insert(
                    r.image_id.clone(),
                    (
                        r.bif,
                        image_gpd(r.mean_depth_nm, r.upper_mean_ecd_nm, r.lower_mean_ecd_nm),
                    ),
                );
            }
        }
    }
    m
}

struct Ctx<'p, 'a> {
    p: &'p Prepared<'a>,
    number: BTreeMap<&'a str, usize>,
    conf: String,
    bond_img: BTreeMap<String, (Option<f64>, Option<f64>)>,
}

/// HTML 보고서를 만든다.
pub(crate) fn render(p: &Prepared<'_>) -> Result<String, ReportError> {
    let mut number = BTreeMap::new();
    for (i, im) in p.analyzed.iter().chain(p.unanalyzed.iter()).enumerate() {
        number.insert(im.id.as_str(), i + 1);
    }
    let ctx = Ctx {
        p,
        number,
        conf: conf_label(p.compare.options.conf),
        bond_img: bond_by_image(p),
    };
    let mut out = String::with_capacity(1 << 20);
    let title = p.title();
    out.push_str("<!DOCTYPE html>\n<html lang=\"ko\">\n<head>\n<meta charset=\"utf-8\">\n");
    out.push_str("<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n");
    out.push_str("<meta name=\"referrer\" content=\"no-referrer\">\n");
    let _ = writeln!(out, "<title>{}</title>", e(&title));
    out.push_str("<style>\n");
    out.push_str(CSS);
    out.push_str("</style>\n</head>\n<body>\n<main class=\"report\">\n");
    cover(&ctx, &mut out);
    summary(&ctx, &mut out);
    toc(&ctx, &mut out);
    for cv in &p.cases {
        case_section(&ctx, cv.case, &mut out);
    }
    image_results(&ctx, &mut out);
    maps(&ctx, &mut out)?;
    excluded(&ctx, &mut out);
    appendix(&ctx, &mut out);
    out.push_str("</main>\n</body>\n</html>\n");
    Ok(out)
}

// ---------------------------------------------------------------------------
// 표지와 한눈 요약
// ---------------------------------------------------------------------------

fn cover(ctx: &Ctx<'_, '_>, out: &mut String) {
    let p = ctx.p;
    let h = &p.input.header;
    out.push_str("<header class=\"cover\" id=\"top\">\n<p class=\"kicker\">Cu pad grain size 분석 보고서 · FIB 이온 채널링 콘트라스트</p>\n");
    let _ = writeln!(out, "<h1>{}</h1>", e(&p.title()));
    out.push_str("<dl class=\"meta\">");
    let mut item = |k: &str, v: &str| {
        let _ = write!(out, "<div><dt>{}</dt><dd>{}</dd></div>", e(k), e(v));
    };
    item("보고서를 만든 시각", &h.created_at);
    let (n_in, n_out) = p.counts();
    let success = p.input.images.iter().filter(|im| im.is_included() && !im.parts.is_empty()).count();
    item("이미지 수", &format!("측정 완료 {success}장 · 미산출 {}장 · 제외 {n_out}장", n_in.saturating_sub(success)));
    if !h.author.trim().is_empty() {
        item("작성자", &h.author);
    }
    out.push_str("</dl>\n");
    if !h.memo.trim().is_empty() {
        let _ = writeln!(
            out,
            "<section class=\"memo-box\"><h2 class=\"small\">메모</h2><div class=\"memo\">{}</div></section>",
            e(&h.memo)
        );
    }
    out.push_str("</header>\n");
}

fn find_cond<'r>(
    p: &'r Prepared<'_>,
    case: Case,
    pos: Position,
    name: &str,
) -> Option<&'r ConditionSummary> {
    p.compare
        .groups
        .iter()
        .find(|g| g.key.case == case && g.key.position == pos)
        .and_then(|g| g.conditions.iter().find(|c| c.condition == name))
}

fn find_bond<'r>(p: &'r Prepared<'_>, case: Case, name: &str) -> Option<&'r BondCondition> {
    p.compare
        .bond
        .iter()
        .find(|b| b.case == case)
        .and_then(|b| b.conditions.iter().find(|c| c.condition == name))
}

fn overview_rows(ctx: &Ctx<'_, '_>, cv: &ConditionView, any_joint: bool, out: &mut String) {
    let p = ctx.p;
    let positions = cv.positions();
    let span = positions.len();
    for (k, &pos) in positions.iter().enumerate() {
        let c = find_cond(p, cv.case, pos, &cv.condition);
        let comb = c.and_then(|c| num::stat_set(&c.combined, Unit::Nm));
        let ecd = c.and_then(|c| num::stat_set(&c.ecd, Unit::Nm));
        let weighted = c.and_then(|c| num::stat_set(&c.area_weighted_ecd, Unit::Nm));
        let _ = write!(
            out,
            "<tr data-case=\"{}\" data-pos=\"{}\" data-cond=\"{}\">",
            cv.case.code(),
            pos.code(),
            e(&cv.condition)
        );
        if k == 0 {
            let _ = write!(
                out,
                "<td rowspan=\"{span}\">{}</td><td rowspan=\"{span}\">{}</td><th scope=\"row\" rowspan=\"{span}\">{}</th><td class=\"n\" rowspan=\"{span}\"><span data-f=\"n\">{}</span>{}</td>",
                e(specimen_label(cv.case)),
                e(cv.analysis.numbered()),
                e(&cv.condition),
                cv.n_included,
                match cv.n_unmeasured {
                    0 => String::new(),
                    k => format!(" (값 없음 {k})"),
                }
            );
        }
        out.push_str(&td(part_label(pos)));
        out.push_str(&tdn("mean", &opt_text(&comb, 0)));
        match &comb {
            Some(s) if s.texts.len() >= 3 => {
                let _ = write!(
                    out,
                    "<td class=\"n\"><span data-f=\"lo\">{}</span>~<span data-f=\"hi\">{}</span></td>",
                    e(&s.text(1)),
                    e(&s.text(2))
                );
            }
            Some(_) => out.push_str(&td("산출 불가(1장)")),
            None => out.push_str(&td("-")),
        }
        out.push_str(&tdn("astm", &astm(c.and_then(|c| c.combined.mean))));
        out.push_str(&tdn("ecd", &opt_text(&ecd, 0)));
        out.push_str(&tdn("area_weighted_ecd", &opt_text(&weighted, 0)));
        if any_joint && k == 0 {
            if cv.analysis == AnalysisKind::Joint {
                let b = find_bond(p, cv.case, &cv.condition);
                let bif = b.and_then(|b| num::est_set(b.bif.estimate, None, Unit::Percent));
                let gpd = b.and_then(|b| num::est_set(b.gpd.estimate, None, Unit::Ratio));
                let bif_t = match &bif {
                    Some(s) => num::with_unit(&s.text(0), Unit::Percent),
                    None => "미산출".into(),
                };
                let _ = write!(
                    out,
                    "<td class=\"n\" rowspan=\"{span}\" data-f=\"bif\">{}</td><td class=\"n\" rowspan=\"{span}\" data-f=\"gpd\">{}</td><td class=\"n\" rowspan=\"{span}\" data-f=\"void\">{}</td><td class=\"n\" rowspan=\"{span}\" data-f=\"ivl\">{}</td>",
                    e(&bif_t),
                    e(&opt_text(&gpd, 0)),
                    e(&void_pore_text(cv.void_total, cv.pore_total)),
                    e(&ivl_text(cv.ivl(), cv.ivl_provisional))
                );
                let review = match b.and_then(|b| p.unreviewed_text(b)) {
                    Some(t) => t,
                    None if b.is_some_and(|b| b.line_counts.total() > 0) => "미확인 없음".into(),
                    None => "-".to_string(),
                };
                let _ = write!(out, "<td rowspan=\"{span}\">{}</td>", e(&review));
            } else {
                let _ = write!(
                    out,
                    "<td rowspan=\"{span}\">-</td><td rowspan=\"{span}\">-</td><td rowspan=\"{span}\">-</td><td rowspan=\"{span}\">-</td><td rowspan=\"{span}\">-</td>"
                );
            }
        }
        out.push_str("</tr>");
    }
}

fn summary(ctx: &Ctx<'_, '_>, out: &mut String) {
    let p = ctx.p;
    out.push_str("<section class=\"summary\" id=\"summary\">\n<h2>한눈 요약</h2>\n");
    if p.conditions.is_empty() {
        out.push_str("<p>분석한 이미지가 없습니다.</p>\n");
    } else {
        let any_joint = p
            .conditions
            .iter()
            .any(|c| c.analysis == AnalysisKind::Joint);
        out.push_str("<div class=\"tw\"><table class=\"overview\"><caption>조건별 결과 (평균 절편 길이는 die마다 같은 무게)</caption><thead><tr>");
        let mut heads: Vec<String> = vec![
            "시편".into(),
            "분석".into(),
            "조건".into(),
            "장수".into(),
            "부위".into(),
            "평균 절편 길이 (nm)".into(),
            format!("{} 신뢰구간 (nm)", ctx.conf),
            "ASTM 번호".into(),
            "평균 ECD (nm)".into(),
            "면적 가중 ECD (nm)".into(),
        ];
        if any_joint {
            heads.extend([
                "BIF".into(),
                "GPD".into(),
                "계면 void 수".into(),
                "IVL".into(),
                "접합선 검토".into(),
            ]);
        }
        for h in &heads {
            out.push_str(&th(h));
        }
        out.push_str("</tr></thead><tbody>");
        for cv in &p.conditions {
            overview_rows(ctx, cv, any_joint, out);
        }
        out.push_str("</tbody></table></div>\n");
    }

    // 조건 비교 문장(조건이 둘 이상인 묶음만).
    let mut items: Vec<String> = Vec::new();
    for g in &p.compare.groups {
        if g.comparisons.is_empty() {
            continue;
        }
        let parts: Vec<String> = g
            .comparisons
            .iter()
            .flat_map(|c| {
                c.sentences
                    .iter()
                    .take(2)
                    .map(|s| status::screen_words(&s.text))
            })
            .collect();
        if parts.is_empty() {
            continue;
        }
        items.push(format!(
            "<li><a href=\"#{}\"><strong>{}</strong></a> {}</li>",
            group_id(g.key.case, g.key.position),
            e(&group_short(g.key.case, g.key.position)),
            e(&parts.join(" "))
        ));
    }
    for b in &p.compare.bond {
        if b.comparisons.is_empty() {
            continue;
        }
        let parts: Vec<String> = b
            .comparisons
            .iter()
            .flat_map(|c| {
                c.sentences
                    .iter()
                    .take(2)
                    .map(|s| status::screen_words(&s.text))
            })
            .collect();
        if parts.is_empty() {
            continue;
        }
        items.push(format!(
            "<li><a href=\"#bond-{}\"><strong>{} · 접합면</strong></a> {}</li>",
            b.case.code(),
            e(specimen_label(b.case)),
            e(&parts.join(" "))
        ));
    }
    if !items.is_empty() {
        out.push_str(
            "<h3>조건 비교</h3>\n<p class=\"desc\">차이는 비교 조건에서 같은 CASE·부위의 기준 조건을 뺀 값입니다.</p>\n<ul class=\"lead\">",
        );
        for i in &items {
            out.push_str(i);
        }
        out.push_str("</ul>\n");
    }

    // 결과 알림.
    let lines = status::result_lines(p);
    if !lines.is_empty() {
        out.push_str("<h3>알림</h3>\n<ul class=\"notices\">");
        for (warn, msg, ids) in &lines {
            let mark = if *warn {
                tag("warn", "주의")
            } else {
                tag("info", "참고")
            };
            let _ = write!(out, "<li>{mark} {}", e(msg));
            if !ids.is_empty() {
                let names: Vec<String> = ids.iter().map(|id| label_of(ctx, id)).collect();
                let _ = write!(
                    out,
                    " <span class=\"ids\">해당 이미지: {}</span>",
                    e(&names.join(", "))
                );
            }
            out.push_str("</li>");
        }
        out.push_str("</ul>\n");
    }
    out.push_str("<p class=\"desc\">값의 정의, 분석 방법과 설정, 장비 정보와 처리 기록, 프로그램 버전은 맨 뒤 <a href=\"#appendix\">부록</a>에 있습니다.</p>\n");
    out.push_str("</section>\n");
}

fn label_of(ctx: &Ctx<'_, '_>, id: &str) -> String {
    match ctx.number.get(id) {
        Some(n) => format!("#{n} {}", ctx.p.name_of(id)),
        None => ctx.p.name_of(id),
    }
}

fn toc(ctx: &Ctx<'_, '_>, out: &mut String) {
    out.push_str("<nav class=\"toc\" aria-label=\"목차\"><h2 class=\"small\">목차</h2><ol>");
    out.push_str("<li><a href=\"#summary\">한눈 요약</a></li>");
    for cv in &ctx.p.cases {
        let _ = write!(
            out,
            "<li><a href=\"#{}\">{}</a><ol>",
            cv.case.code(),
            e(specimen_label(cv.case))
        );
        for g in ctx
            .p
            .compare
            .groups
            .iter()
            .filter(|g| g.key.case == cv.case)
        {
            let _ = write!(
                out,
                "<li><a href=\"#{}\">{}</a></li>",
                group_id(g.key.case, g.key.position),
                e(&group_title(g.key.position))
            );
        }
        if ctx.p.compare.bond.iter().any(|b| b.case == cv.case) {
            let _ = write!(
                out,
                "<li><a href=\"#bond-{}\">접합면 (BIF·GPD·void 수·IVL)</a></li>",
                cv.case.code()
            );
        }
        out.push_str("</ol></li>");
    }
    out.push_str("<li><a href=\"#images\">이미지별 결과</a></li><li><a href=\"#maps\">grain 지도</a></li><li><a href=\"#excluded\">제외 이미지</a></li>");
    out.push_str("<li><a href=\"#appendix\">부록</a><ol><li><a href=\"#definitions\">값의 정의</a></li><li><a href=\"#methods\">분석 방법과 설정</a></li><li><a href=\"#records\">이미지별 장비 정보·처리 기록</a></li><li><a href=\"#program\">프로그램 버전</a></li></ol></li></ol></nav>\n");
}

// ---------------------------------------------------------------------------
// CASE별 결과
// ---------------------------------------------------------------------------

fn case_section(ctx: &Ctx<'_, '_>, case: Case, out: &mut String) {
    let p = ctx.p;
    let _ = write!(
        out,
        "<section class=\"case\" id=\"{}\">\n<h2>{}</h2>\n<p class=\"desc\">{}</p>\n",
        case.code(),
        e(specimen_label(case)),
        e(case_desc(case))
    );
    for g in p.compare.groups.iter().filter(|g| g.key.case == case) {
        group_section(ctx, g, out);
    }
    for b in p.compare.bond.iter().filter(|b| b.case == case) {
        bond_section(ctx, b, out);
    }
    out.push_str("</section>\n");
}

fn reference_text(state: ReferenceState, cond: Option<&str>) -> String {
    match (state, cond) {
        (ReferenceState::Global | ReferenceState::GroupChoice, Some(c)) => {
            format!("기준 조건: {c} · 차이는 '조건 − 기준'입니다.")
        }
        (ReferenceState::SingleCondition, _) => {
            "조건이 하나뿐이라 그 조건의 값만 보입니다.".to_string()
        }
        _ => "기준 조건이 없어 기준 대비 차이를 내지 않았습니다.".to_string(),
    }
}

fn stat_note(c: &ConditionSummary) -> String {
    let mut notes: Vec<String> = Vec::new();
    match c.combined.status {
        StatStatus::SingleImage => notes.push("이미지 1장: 신뢰구간 산출 불가".into()),
        StatStatus::NoData => notes.push("값 없음".into()),
        StatStatus::LowPrecision => {
            let r = c
                .combined
                .rel_precision
                .map(|r| num::with_unit(&num::one(Unit::Percent, r).text(0), Unit::Percent))
                .unwrap_or_else(|| "-".into());
            notes.push(format!("상대 정확도 {r}: die를 더 넣으세요"));
        }
        StatStatus::Ok => {}
    }
    if c.n_manual_edit > 0 {
        notes.push(format!("손으로 고친 이미지 {}장", c.n_manual_edit));
    }
    if c.n_pixel_vs_group > 0 {
        notes.push(format!("픽셀 크기가 다른 이미지 {}장", c.n_pixel_vs_group));
    }
    notes.join(" · ")
}

fn group_section(ctx: &Ctx<'_, '_>, g: &GroupReport, out: &mut String) {
    let (case, pos) = (g.key.case, g.key.position);
    let _ = write!(
        out,
        "<section class=\"group\" id=\"{}\">\n<h3>{}</h3>\n<p class=\"ref\">{}</p>\n",
        group_id(case, pos),
        e(&group_title(pos)),
        e(&reference_text(
            g.reference.state,
            g.reference.condition.as_deref()
        ))
    );
    let conf = &ctx.conf;
    out.push_str("<div class=\"tw\"><table class=\"cond\"><caption>조건별 결과 (die마다 같은 무게)</caption><thead><tr>");
    for h in [
        "조건".to_string(),
        "장수".to_string(),
        "평균 절편 길이 (nm)".to_string(),
        format!("{conf} 신뢰구간 (nm)"),
        "추정 정밀도 ± (nm)".to_string(),
        "ASTM 번호".to_string(),
        "평균 ECD (nm)".to_string(),
        "면적 가중 ECD (nm)".to_string(),
        format!("면적 가중 ECD {conf} 신뢰구간 (nm)"),
        "면적 가중 ECD 산출 Die 수".to_string(),
        "가로 (nm)".to_string(),
        "세로 (nm)".to_string(),
        "알림".to_string(),
    ] {
        out.push_str(&th(&h));
    }
    out.push_str("</tr></thead><tbody>");
    for c in &g.conditions {
        let comb = num::stat_set(&c.combined, Unit::Nm);
        let hs = num::stat_set(&c.horizontal, Unit::Nm);
        let vs = num::stat_set(&c.vertical, Unit::Nm);
        let ecd = num::stat_set(&c.ecd, Unit::Nm);
        let weighted = num::stat_set(&c.area_weighted_ecd, Unit::Nm);
        let _ = write!(
            out,
            "<tr data-case=\"{}\" data-pos=\"{}\" data-cond=\"{}\"><th scope=\"row\">{}{}</th>",
            case.code(),
            pos.code(),
            e(&c.condition),
            e(&c.condition),
            if c.is_reference {
                format!(" {}", tag("ref", "기준"))
            } else {
                String::new()
            }
        );
        let mut sub: Vec<String> = Vec::new();
        if c.n_excluded > 0 {
            sub.push(format!("뺌 {}", c.n_excluded));
        }
        if c.n_missing > 0 {
            sub.push(format!("미산출 {}", c.n_missing));
        }
        let _ = write!(
            out,
            "<td class=\"n\"><span data-f=\"n\">{}</span>{}</td>",
            c.combined.n,
            if sub.is_empty() {
                String::new()
            } else {
                format!("<span class=\"sub\"> ({})</span>", e(&sub.join(", ")))
            }
        );
        out.push_str(&tdn("mean", &opt_text(&comb, 0)));
        match &comb {
            Some(s) if s.texts.len() >= 4 => {
                let _ = write!(
                    out,
                    "<td class=\"n\"><span data-f=\"lo\">{}</span>~<span data-f=\"hi\">{}</span></td>",
                    e(&s.text(1)),
                    e(&s.text(2))
                );
                out.push_str(&tdn("hw", &s.text(3)));
            }
            _ => {
                out.push_str(&td("산출 불가"));
                out.push_str(&td("-"));
            }
        }
        out.push_str(&tdn("astm", &astm(c.combined.mean)));
        out.push_str(&tdn("ecd", &opt_text(&ecd, 0)));
        out.push_str(&tdn("area_weighted_ecd", &opt_text(&weighted, 0)));
        out.push_str(&tdn("area_weighted_ecd_ci", &range_text(&weighted, Unit::Nm)));
        out.push_str(&tdn("area_weighted_ecd_n", &c.area_weighted_ecd.n.to_string()));
        out.push_str(&tdn("h", &opt_text(&hs, 0)));
        out.push_str(&tdn("v", &opt_text(&vs, 0)));
        let mut note = stat_note(c);
        if c.combined.status == StatStatus::SingleImage
            && let Some(v) = c
                .images
                .iter()
                .find(|r| r.included && r.intercepts.combined_nm.is_some())
                .and_then(|r| r.intercepts.combined_nm)
        {
            note.push_str(&format!(
                " · 개별 측정값 {}",
                num::with_unit(&num::one(Unit::Nm, v).text(0), Unit::Nm)
            ));
        }
        out.push_str(&td(&note));
        out.push_str("</tr>");
    }
    out.push_str("</tbody></table></div>\n");

    if !g.comparisons.is_empty() {
        out.push_str("<div class=\"tw\"><table class=\"diff\"><caption>기준 대비 차이 (조건 − 기준)</caption><thead><tr>");
        for h in [
            "조건".to_string(),
            "기준".to_string(),
            "평균 절편 길이 차이 (nm)".to_string(),
            format!("{conf} 신뢰구간 (nm, Welch)"),
            "0 포함".to_string(),
            "변화율 (참고)".to_string(),
            "가로 차이 (nm)".to_string(),
            "세로 차이 (nm)".to_string(),
            "평균 ECD 차이 (nm)".to_string(),
            "면적 가중 ECD 차이 (nm)".to_string(),
            format!("면적 가중 ECD 차이의 {conf} 구간 (nm)"),
        ] {
            out.push_str(&th(&h));
        }
        out.push_str("</tr></thead><tbody>");
        for cmp in &g.comparisons {
            let d = num::diff_set(&cmp.combined, Unit::Nm);
            let dh = num::diff_set(&cmp.horizontal, Unit::Nm);
            let dv = num::diff_set(&cmp.vertical, Unit::Nm);
            let de = num::diff_set(&cmp.ecd, Unit::Nm);
            let dw = num::diff_set(&cmp.area_weighted_ecd, Unit::Nm);
            let rel = cmp
                .combined
                .rel_change
                .map(|r| {
                    num::with_unit(&signed(&num::one(Unit::Percent, r).text(0)), Unit::Percent)
                })
                .unwrap_or_else(|| "-".into());
            let _ = write!(
                out,
                "<tr data-case=\"{}\" data-pos=\"{}\" data-cond=\"{}\"><th scope=\"row\">{}</th>{}",
                case.code(),
                pos.code(),
                e(&cmp.condition),
                e(&cmp.condition),
                td(&cmp.reference)
            );
            out.push_str(&tdn("d", &opt_text(&d, 0)));
            match &d {
                Some(s) if s.texts.len() >= 3 => {
                    let _ = write!(
                        out,
                        "<td class=\"n\"><span data-f=\"dlo\">{}</span>~<span data-f=\"dhi\">{}</span></td>",
                        e(&s.text(1)),
                        e(&s.text(2))
                    );
                }
                _ => out.push_str(&td("산출 불가")),
            }
            out.push_str(&td(match cmp.combined.contains_zero {
                Some(true) => "예 (차이가 있다고 보기 어려움)",
                Some(false) => "아니오",
                None => "-",
            }));
            out.push_str(&tdn("rel", &rel));
            out.push_str(&tdn("dh", &opt_text(&dh, 0)));
            out.push_str(&tdn("dv", &opt_text(&dv, 0)));
            out.push_str(&tdn("decd", &opt_text(&de, 0)));
            out.push_str(&tdn("d_area_weighted_ecd", &opt_text(&dw, 0)));
            out.push_str(&tdn("d_area_weighted_ecd_ci", &range_text(&dw, Unit::Nm)));
            out.push_str("</tr>");
        }
        out.push_str("</tbody></table></div>\n");
    }
    out.push_str("<div class=\"sentences\"><h4>결과 설명</h4>");
    sentences_html(&g.sentences, out);
    for c in &g.conditions {
        sentences_html(&c.sentences, out);
    }
    for cmp in &g.comparisons {
        sentences_html(&cmp.sentences, out);
    }
    out.push_str("</div>\n");

    let (chart, hist) = group_charts(ctx.p, g, &ctx.conf);
    let _ = writeln!(
        out,
        "<div class=\"charts\"><figure class=\"chart-box\">{}<figcaption>채운 표식: 조건 평균 · 막대: {} 신뢰구간 · 빈 동그라미: die(이미지)별 값 · 점선: 기준 조건 평균</figcaption></figure><figure class=\"chart-box\">{}<figcaption>조건마다 같은 구간으로 센 grain 비율입니다. 평균 ECD는 최소 grain 크기 기준에 따라 달라집니다.</figcaption></figure></div>",
        chart_condition_means(&chart),
        e(&ctx.conf),
        chart_histograms(&hist)
    );
    out.push_str("</section>\n");
}

/// 비교 묶음 하나의 그래프 자료: 조건별 평균 절편 길이와 ECD 분포.
///
/// 보고서 HTML과 결과 화면([`crate::render_charts`])이 같은 함수를 써서 같은 그래프를 그린다.
pub(crate) fn group_charts(
    p: &Prepared<'_>,
    g: &GroupReport,
    conf: &str,
) -> (MeansChart, HistogramChart) {
    let pos = g.key.position;
    let name = group_short(g.key.case, pos);
    let series: Vec<MeansSeries> = g
        .conditions
        .iter()
        .map(|c| MeansSeries {
            name: c.condition.clone(),
            mean: c.combined.mean,
            ci: c.combined.ci.as_ref().map(|i| (i.lower, i.upper)),
            dies: c
                .images
                .iter()
                .filter(|r| r.included)
                .filter_map(|r| r.intercepts.combined_nm)
                .collect(),
            is_reference: c.is_reference,
            note: format!("die {}개", c.combined.n),
        })
        .collect();
    let chart = MeansChart {
        title: format!("{name} — 조건별 평균 절편 길이"),
        axis_label: "평균 절편 길이 (nm)".into(),
        kind: ValueKind::Nm,
        zero_based: false,
        conf_label: conf.to_string(),
        series,
    };
    let by_id: BTreeMap<&str, &ImageRecord> = p
        .input
        .images
        .iter()
        .map(|im| (im.id.as_str(), im))
        .collect();
    let hist = HistogramChart {
        title: format!("{name} — ECD 분포 (잘리지 않은 grain 개수 기준)"),
        axis_label: "ECD (nm)".into(),
        series: g
            .conditions
            .iter()
            .map(|c| HistSeries {
                name: c.condition.clone(),
                values: ecd_values(&by_id, c, pos),
            })
            .collect(),
    };
    (chart, hist)
}

/// 조건 하나·부위 하나에서 계산에 들어간 이미지의 잘리지 않은 grain ECD.
fn ecd_values(
    by_id: &BTreeMap<&str, &ImageRecord>,
    c: &ConditionSummary,
    pos: Position,
) -> Vec<f64> {
    let mut v = Vec::new();
    for r in c.images.iter().filter(|r| r.included) {
        if let Some(im) = by_id.get(r.image_id.as_str())
            && let Some(part) = im.parts.iter().find(|p| p.position == pos)
        {
            v.extend(part.grains.iter().filter(|g| !g.cut).map(|g| g.ecd_nm));
        }
    }
    v
}

fn bond_status_text(s: BondStatus) -> &'static str {
    match s {
        BondStatus::NoDies => "계산에 들어간 이미지 없음",
        BondStatus::NoOverlap => "겹침 구간 없음",
        BondStatus::NoStraddlers => "걸친 grain 없음(미산출)",
        BondStatus::NoEcd => "평균 ECD 없음(미산출)",
        BondStatus::FewDies => "유효 die 3개 미만: 신뢰구간 없음",
        BondStatus::LeaveOneOutUndefined => "신뢰구간을 낼 수 없음",
        BondStatus::Ok => "",
    }
}

fn bond_section(ctx: &Ctx<'_, '_>, b: &BondReport, out: &mut String) {
    let case = b.case;
    let conf = &ctx.conf;
    let _ = write!(
        out,
        "<section class=\"group\" id=\"bond-{}\">\n<h3>분석 2 접합면 (BIF·GPD·void 수·IVL)</h3>\n<p class=\"unverified\">{} {}</p>\n<p class=\"ref\">{}</p>\n",
        case.code(),
        tag("warn", "정확도 미확인"),
        e(
            "BIF와 GPD는 정확도를 확인하지 않은 값입니다. 큰 차이를 보는 지표로 쓰세요. 신뢰구간 반폭은 추정 정밀도입니다."
        ),
        e(&reference_text(
            b.reference.state,
            b.reference.condition.as_deref()
        ))
    );
    out.push_str(
        "<div class=\"tw\"><table class=\"bond\"><caption>조건별 접합면 결과</caption><thead><tr>",
    );
    for h in [
        "조건".to_string(),
        "장수".to_string(),
        "BIF".to_string(),
        format!("BIF {conf} 신뢰구간"),
        "GPD".to_string(),
        format!("GPD {conf} 신뢰구간"),
        "계면 void 수".to_string(),
        "IVL".to_string(),
        "IVL (의심 포함)".to_string(),
        "접합선 자동 / 미확인 후보 / 자동 후보 확인 / 직접 위치 수정".to_string(),
        "걸친 grain 수 (기여 die 수)".to_string(),
        "위 / 아래 평균 ECD (nm)".to_string(),
        "상태".to_string(),
    ] {
        out.push_str(&th(&h));
    }
    out.push_str("</tr></thead><tbody>");
    for c in &b.conditions {
        let cv = ctx.p.conditions.iter().find(|v| {
            v.case == case && v.analysis == AnalysisKind::Joint && v.condition == c.condition
        });
        bond_row(ctx.p, c, case, cv, out);
    }
    out.push_str("</tbody></table></div>\n");
    if !b.comparisons.is_empty() {
        out.push_str("<div class=\"tw\"><table class=\"bond-diff\"><caption>기준 대비 차이 (조건 − 기준)</caption><thead><tr>");
        for h in [
            "조건".to_string(),
            "기준".to_string(),
            "BIF 차이".to_string(),
            format!("{conf} 신뢰구간"),
            "GPD 차이".to_string(),
            format!("{conf} 신뢰구간"),
        ] {
            out.push_str(&th(&h));
        }
        out.push_str("</tr></thead><tbody>");
        for cmp in &b.comparisons {
            let bd = num::est_set(cmp.bif.diff, cmp.bif.ci.as_ref(), Unit::PercentPoint);
            let gd = num::est_set(cmp.gpd.diff, cmp.gpd.ci.as_ref(), Unit::Ratio);
            let _ = write!(
                out,
                "<tr data-case=\"{}\" data-cond=\"{}\"><th scope=\"row\">{}</th>{}",
                case.code(),
                e(&cmp.condition),
                e(&cmp.condition),
                td(&cmp.reference)
            );
            out.push_str(&tdn(
                "bifd",
                &opt_text(&bd, 0).replace("미산출", "산출 불가"),
            ));
            out.push_str(&td(&range_text(&bd, Unit::PercentPoint)));
            out.push_str(&tdn(
                "gpdd",
                &opt_text(&gd, 0).replace("미산출", "산출 불가"),
            ));
            out.push_str(&td(&range_text(&gd, Unit::Ratio)));
            out.push_str("</tr>");
        }
        out.push_str("</tbody></table></div>\n");
    }
    out.push_str("<div class=\"sentences\"><h4>결과 설명</h4>");
    sentences_html(&b.sentences, out);
    for c in &b.conditions {
        sentences_html(&c.sentences, out);
    }
    for cmp in &b.comparisons {
        sentences_html(&cmp.sentences, out);
    }
    out.push_str("</div>\n");
    let (bif, gpd) = bond_charts(b, &ctx.conf);
    let _ = writeln!(
        out,
        "<div class=\"charts\"><figure class=\"chart-box\">{}<figcaption>BIF: 접합선 겹침 길이 가운데 양쪽 pad에 걸친 grain이 차지하는 비율. 빈 동그라미는 die별 값입니다.</figcaption></figure><figure class=\"chart-box\">{}<figcaption>GPD: 걸친 grain이 넘어간 평균 깊이 ÷ 위·아래 평균 ECD 중 큰 값. 빈 동그라미는 die별 값입니다.</figcaption></figure></div>",
        chart_condition_means(&bif),
        chart_condition_means(&gpd)
    );
    out.push_str("</section>\n");
}

/// 접합면 지표의 그래프 자료: 조건별 BIF와 GPD(보고서와 결과 화면이 함께 쓴다).
pub(crate) fn bond_charts(b: &BondReport, conf: &str) -> (MeansChart, MeansChart) {
    let case = b.case;
    let bif = MeansChart {
        title: format!("{} — 조건별 BIF (정확도 미확인)", specimen_label(case)),
        axis_label: "BIF (%)".into(),
        kind: ValueKind::Percent,
        zero_based: true,
        conf_label: conf.to_string(),
        series: b
            .conditions
            .iter()
            .map(|c| MeansSeries {
                name: c.condition.clone(),
                mean: c.bif.estimate,
                ci: c.bif.ci.as_ref().map(|i| (i.lower, i.upper)),
                dies: c
                    .images
                    .iter()
                    .filter(|r| r.included)
                    .filter_map(|r| r.bif)
                    .collect(),
                is_reference: c.is_reference,
                note: format!("die {}개", c.bif.n_dies),
            })
            .collect(),
    };
    let gpd = MeansChart {
        title: format!("{} — 조건별 GPD (정확도 미확인)", specimen_label(case)),
        axis_label: "GPD (무차원)".into(),
        kind: ValueKind::Ratio,
        zero_based: true,
        conf_label: conf.to_string(),
        series: b
            .conditions
            .iter()
            .map(|c| MeansSeries {
                name: c.condition.clone(),
                mean: c.gpd.estimate,
                ci: c.gpd.ci.as_ref().map(|i| (i.lower, i.upper)),
                dies: c
                    .images
                    .iter()
                    .filter(|r| r.included)
                    .filter_map(|r| {
                        image_gpd(r.mean_depth_nm, r.upper_mean_ecd_nm, r.lower_mean_ecd_nm)
                    })
                    .collect(),
                is_reference: c.is_reference,
                note: format!("걸친 grain {}개", c.straddle_grain_count),
            })
            .collect(),
    };
    (bif, gpd)
}

fn bond_row(
    p: &Prepared<'_>,
    c: &BondCondition,
    case: Case,
    cv: Option<&ConditionView>,
    out: &mut String,
) {
    let bif = num::est_set(c.bif.estimate, c.bif.ci.as_ref(), Unit::Percent);
    let gpd = num::est_set(c.gpd.estimate, c.gpd.ci.as_ref(), Unit::Ratio);
    let _ = write!(
        out,
        "<tr data-case=\"{}\" data-cond=\"{}\"><th scope=\"row\">{}{}</th>",
        case.code(),
        e(&c.condition),
        e(&c.condition),
        if c.is_reference {
            format!(" {}", tag("ref", "기준"))
        } else {
            String::new()
        }
    );
    let _ = write!(
        out,
        "<td class=\"n\"><span data-f=\"bn\">{}</span></td>",
        c.n_images.saturating_sub(c.n_excluded)
    );
    out.push_str(&tdn("bif", &opt_text(&bif, 0)));
    match &bif {
        Some(s) if s.texts.len() >= 3 => {
            let _ = write!(
                out,
                "<td class=\"n\"><span data-f=\"biflo\">{}</span>~<span data-f=\"bifhi\">{}</span>%</td>",
                e(&s.text(1)),
                e(&s.text(2))
            );
        }
        _ => out.push_str(&td("산출 불가")),
    }
    out.push_str(&tdn("gpd", &opt_text(&gpd, 0)));
    match &gpd {
        Some(s) if s.texts.len() >= 3 => {
            let _ = write!(
                out,
                "<td class=\"n\"><span data-f=\"gpdlo\">{}</span>~<span data-f=\"gpdhi\">{}</span></td>",
                e(&s.text(1)),
                e(&s.text(2))
            );
        }
        _ => out.push_str(&td("산출 불가")),
    }
    out.push_str(&tdn(
        "void",
        &void_pore_text(cv.and_then(|v| v.void_total), cv.and_then(|v| v.pore_total)),
    ));
    let provisional = cv.is_none_or(|v| v.ivl_provisional);
    out.push_str(&tdn(
        "ivl",
        &ivl_text(cv.and_then(ConditionView::ivl), provisional),
    ));
    out.push_str(&tdn(
        "ivls",
        &ivl_text(cv.and_then(ConditionView::ivl_with_suspected), provisional),
    ));
    out.push_str(&td(&format!(
        "{} / {} / {} / {}{}{}",
        c.line_counts.auto,
        c.line_counts.candidate,
        c.line_counts.confirmed,
        c.line_counts.manual,
        p.unreviewed_text(c)
            .map(|t| format!(" ({t})"))
            .unwrap_or_default(),
        match p.unknown_lines(c) {
            0 => String::new(),
            k => format!(" (자동 가운데 출처 기록 없음 {k}장)"),
        }
    )));
    out.push_str(&td(&format!(
        "{} ({})",
        c.straddle_grain_count, c.n_dies_straddling
    )));
    let ecd = |v: Option<f64>| {
        v.map(|v| num::one(Unit::Nm, v).text(0))
            .unwrap_or_else(|| "-".into())
    };
    out.push_str(&td(&format!(
        "{} / {}",
        ecd(c.upper_mean_ecd_nm),
        ecd(c.lower_mean_ecd_nm)
    )));
    let mut st: Vec<&str> = Vec::new();
    for s in [c.bif.status, c.gpd.status] {
        let t = bond_status_text(s);
        if !t.is_empty() && !st.contains(&t) {
            st.push(t);
        }
    }
    if c.bif.clipped || c.gpd.clipped {
        st.push("범위로 자름");
    }
    out.push_str(&td(&st.join(" · ")));
    out.push_str("</tr>");
}

// ---------------------------------------------------------------------------
// 이미지별 결과
// ---------------------------------------------------------------------------

/// 이미지 표의 '표시' 칸: 손으로 고친 것과 접합선(자세한 확인 기록은 부록).
fn marks_text(im: &ImageRecord) -> String {
    let cut = format!("Cu 내부를 자른 변 {}개", im.cut_edges.len());
    let line;
    let mut v: Vec<&str> = Vec::new();
    match im.region() {
        RegionSource::PadEdited => v.push("pad 수동 수정"),
        RegionSource::CuRoiEdited => v.push("ROI 수동 수정"),
        RegionSource::FullImage => v.push("영상 전체를 분석 영역으로"),
        RegionSource::PadAuto | RegionSource::CuRoiAuto => {}
    }
    if !im.cut_edges.is_empty() {
        v.push(&cut);
    }
    if im.analysis == AnalysisKind::Joint {
        match im.line_source() {
            Some(pg_compare::BondLineSource::Auto) => {}
            Some(b) => {
                line = format!("접합선 {}", b.label());
                v.push(&line);
            }
            None if im.bond.is_some() => v.push("접합선 출처 기록 없음"),
            None => {}
        }
    }
    if v.is_empty() {
        "-".into()
    } else {
        v.join(" · ")
    }
}

fn image_results(ctx: &Ctx<'_, '_>, out: &mut String) {
    let p = ctx.p;
    out.push_str("<section class=\"images\" id=\"images\">\n<h2>이미지별 결과</h2>\n<p class=\"desc\">계산에 들어간 이미지입니다. 뺀 이미지는 '제외 이미지'에 있습니다.</p>\n");
    let mut any = false;
    for cv in &p.cases {
        let case = cv.case;
        let images = p.included_of(case);
        if images.is_empty() {
            continue;
        }
        any = true;
        let joint = images.iter().any(|i| i.analysis == AnalysisKind::Joint);
        let _ = write!(
            out,
            "<h3 id=\"img-{}\">{}</h3><div class=\"tw\"><table class=\"img\"><thead><tr>",
            case.code(),
            e(specimen_label(case))
        );
        let mut heads = vec![
            "#",
            "조건",
            "파일",
            "분석",
            "부위",
            "평균 절편 (nm)",
            "ASTM 번호",
            "평균 ECD (nm)",
            "면적 가중 ECD (nm)",
            "grain 수",
            "관찰각",
            "세로 적용 배율",
        ];
        if joint {
            heads.extend(["BIF", "GPD", "계면 void 수", "IVL"]);
        }
        heads.push("표시");
        for h in heads {
            out.push_str(&th(h));
        }
        out.push_str("</tr></thead><tbody>");
        let cols = if joint { 17 } else { 13 };
        for im in &images {
            let no = ctx.number.get(im.id.as_str()).copied().unwrap_or(0);
            if im.parts.is_empty() {
                let _ = write!(
                    out,
                    "<tr><td>{no}</td>{}{}<td colspan=\"{}\">분석 결과 없음</td></tr>",
                    td(&im.condition),
                    td(&im.display_name()),
                    cols - 3
                );
                continue;
            }
            let span = im.parts.len();
            for (k, part) in im.parts.iter().enumerate() {
                let nm = |v: Option<f64>| {
                    v.map(|v| num::one(Unit::Nm, v).text(0))
                        .unwrap_or_else(|| "미산출".into())
                };
                let _ = write!(
                    out,
                    "<tr data-case=\"{}\" data-pos=\"{}\" data-cond=\"{}\" data-img=\"{}\">",
                    case.code(),
                    part.position.code(),
                    e(&im.condition),
                    e(&im.id)
                );
                if k == 0 {
                    let _ = write!(
                        out,
                        "<td rowspan=\"{span}\">{no}</td><td rowspan=\"{span}\">{}</td><td rowspan=\"{span}\">{}</td><td rowspan=\"{span}\">{}</td>",
                        e(&im.condition),
                        e(&im.display_name()),
                        e(im.analysis.numbered())
                    );
                }
                out.push_str(&td(part_label(part.position)));
                out.push_str(&tdn("combined", &nm(part.combined_nm)));
                out.push_str(&tdn("astm", &astm(part.combined_nm)));
                out.push_str(&tdn("ecd", &nm(part.mean_ecd_nm)));
                out.push_str(&tdn("area_weighted_ecd", &nm(part.area_weighted_ecd_nm)));
                out.push_str(&tdn("grains", &part.grain_count.to_string()));
                out.push_str(&tdn("angle", &angle_text(im)));
                out.push_str(&tdn("vertical_factor", &num::short(im.vertical_scale)));
                if k == 0 {
                    if joint {
                        if im.analysis == AnalysisKind::Joint {
                            let (bif, gpd) = ctx.bond_img.get(&im.id).copied().unwrap_or_default();
                            let bif_t = bif
                                .map(|v| {
                                    num::with_unit(
                                        &num::one(Unit::Percent, v).text(0),
                                        Unit::Percent,
                                    )
                                })
                                .unwrap_or_else(|| "미산출".into());
                            let gpd_t = gpd
                                .map(|v| num::one(Unit::Ratio, v).text(0))
                                .unwrap_or_else(|| "미산출".into());
                            let voids = void_pore_text(
                                im.bond.as_ref().and_then(|b| b.void_count),
                                im.bond.as_ref().and_then(|b| b.pore_count),
                            );
                            let ivl = match im.bond.as_ref() {
                                Some(b) => ivl_text(b.ivl(), b.ivl_provisional()),
                                None => "미산출".to_string(),
                            };
                            let _ = write!(
                                out,
                                "<td class=\"n\" rowspan=\"{span}\" data-f=\"bif\">{}</td><td class=\"n\" rowspan=\"{span}\" data-f=\"gpd\">{}</td><td class=\"n\" rowspan=\"{span}\" data-f=\"void\">{}</td><td class=\"n\" rowspan=\"{span}\" data-f=\"ivl\">{}</td>",
                                e(&bif_t),
                                e(&gpd_t),
                                e(&voids),
                                e(&ivl)
                            );
                        } else {
                            let _ = write!(
                                out,
                                "<td rowspan=\"{span}\">-</td><td rowspan=\"{span}\">-</td><td rowspan=\"{span}\">-</td><td rowspan=\"{span}\">-</td>"
                            );
                        }
                    }
                    let _ = write!(out, "<td rowspan=\"{span}\">{}</td>", e(&marks_text(im)));
                }
                out.push_str("</tr>");
            }
        }
        out.push_str("</tbody></table></div>\n");
    }
    if !any {
        out.push_str("<p>계산에 들어간 이미지가 없습니다.</p>\n");
    }
    out.push_str("</section>\n");
}

// ---------------------------------------------------------------------------
// grain 지도
// ---------------------------------------------------------------------------

fn pts_attr(pts: &[[f64; 2]], sx: f64, sy: f64) -> String {
    let mut s = String::with_capacity(pts.len() * 12);
    for (i, p) in pts.iter().enumerate() {
        if i > 0 {
            s.push(' ');
        }
        let _ = write!(s, "{:.1},{:.1}", p[0] * sx, p[1] * sy);
    }
    s
}

fn outline_svg(im: &ImageRecord, fw: u32, fh: u32) -> String {
    let aw = if im.analysis_width > 0 {
        im.analysis_width
    } else {
        fw
    };
    let ah = if im.analysis_height > 0 {
        im.analysis_height
    } else {
        fh
    };
    let sx = f64::from(fw) / f64::from(aw.max(1));
    let sy = f64::from(fh) / f64::from(ah.max(1));
    let mut s = format!(
        "<svg class=\"ov ov-o\" viewBox=\"0 0 {fw} {fh}\" preserveAspectRatio=\"none\" aria-hidden=\"true\">"
    );
    let used = im.outline();
    let edited = im.region().is_edited()
        && !im.outline_used.is_empty()
        && im.outline_used != im.outline_auto;
    if edited && im.outline_auto.len() >= 2 {
        let a = pts_attr(&im.outline_auto, sx, sy);
        let _ = write!(
            s,
            "<polygon points=\"{a}\" class=\"o-auto-bg\"/><polygon points=\"{a}\" class=\"o-auto\"/>"
        );
    }
    if used.len() >= 2 {
        let u = pts_attr(used, sx, sy);
        let _ = write!(
            s,
            "<polygon points=\"{u}\" class=\"o-bg\"/><polygon points=\"{u}\" class=\"o-used\"/>"
        );
    }
    let line = |l: &[[f64; 2]; 2], cls: &str, s: &mut String| {
        let _ = write!(
            s,
            "<line x1=\"{:.1}\" y1=\"{:.1}\" x2=\"{:.1}\" y2=\"{:.1}\" class=\"{cls}\"/>",
            l[0][0] * sx,
            l[0][1] * sy,
            l[1][0] * sx,
            l[1][1] * sy
        );
    };
    for &i in &im.cut_edges {
        if let (Some(a), Some(b)) = (used.get(i), used.get((i + 1) % used.len().max(1))) {
            line(&[*a, *b], "o-cut", &mut s);
        }
    }
    if let (Some(a), Some(u)) = (&im.bond_line_auto, &im.bond_line_used)
        && a != u
    {
        line(a, "b-bg", &mut s);
        line(a, "b-auto", &mut s);
    }
    if let Some(u) = im.bond_line_used.as_ref().or(im.bond_line_auto.as_ref()) {
        line(u, "b-bg", &mut s);
        let cls = if im.line_source() == Some(pg_compare::BondLineSource::Candidate) {
            "b-used b-cand"
        } else {
            "b-used"
        };
        line(u, cls, &mut s);
    }
    s.push_str("</svg>");
    s
}

fn maps(ctx: &Ctx<'_, '_>, out: &mut String) -> Result<(), ReportError> {
    out.push_str("<section class=\"maps-all\" id=\"maps\">\n<h2>grain 지도</h2>\n");
    let _ = writeln!(
        out,
        "<p class=\"desc\">회색 영상 위에 찾은 grain 경계(노란 선), 분석에 쓴 ROI 윤곽(흰 실선, 검은 테두리), 접합선(굵은 긴 점선, 확인하지 않은 후보는 주황색), 'Cu 내부를 자른 변'(빨간 점선)을 겹쳐 그렸습니다. 고친 이미지는 자동 윤곽·자동 접합선을 짧은 점선으로 함께 그렸습니다. 그림은 긴 변 {MAX_SIDE}화소 이하로 줄였습니다.</p>"
    );
    for cv in &ctx.p.cases {
        let images = ctx.p.included_of(cv.case);
        let code = cv.case.code();
        let _ = write!(
            out,
            "<section class=\"group maps-sec\" id=\"map-{code}\">\n<h3>{}</h3>\n",
            e(specimen_label(cv.case))
        );
        let _ = write!(
            out,
            "<input type=\"checkbox\" class=\"tg tg-b\" id=\"tgb-{code}\" checked><label class=\"tgl\" for=\"tgb-{code}\">grain 경계 겹쳐 보기</label>\n<input type=\"checkbox\" class=\"tg tg-o\" id=\"tgo-{code}\" checked><label class=\"tgl\" for=\"tgo-{code}\">ROI 윤곽·접합선 겹쳐 보기</label>\n<div class=\"maps\">\n"
        );
        let mut n = 0;
        for im in &images {
            let Some(fig) = &im.figure else { continue };
            n += 1;
            let enc = encode_figure(fig, MAX_SIDE, JPEG_QUALITY)?;
            let no = ctx.number.get(im.id.as_str()).copied().unwrap_or(0);
            let alt = format!("#{no} {} grain 지도", im.display_name());
            let _ = write!(
                out,
                "<figure class=\"mapfig\"><div class=\"map\"><img class=\"base\" width=\"{}\" height=\"{}\" alt=\"{}\" src=\"data:image/jpeg;base64,{}\">",
                enc.width,
                enc.height,
                e(&alt),
                base64_encode(&enc.jpeg)
            );
            if let Some(png) = &enc.boundary_png {
                let _ = write!(
                    out,
                    "<img class=\"ov ov-b\" alt=\"\" src=\"data:image/png;base64,{}\">",
                    base64_encode(png)
                );
            }
            out.push_str(&outline_svg(im, fig.width, fig.height));
            let m = marks_text(im);
            let _ = writeln!(
                out,
                "</div><figcaption><strong>#{no} {}</strong> · {} · {}{}</figcaption></figure>",
                e(&im.display_name()),
                e(&im.condition),
                e(im.analysis.numbered()),
                if m == "-" {
                    String::new()
                } else {
                    format!(" · {}", e(&m))
                }
            );
        }
        if n == 0 {
            out.push_str("<p>그림이 있는 이미지가 없습니다.</p>\n");
        }
        out.push_str("</div>\n</section>\n");
    }
    if ctx.p.cases.is_empty() {
        out.push_str("<p>그림이 있는 이미지가 없습니다.</p>\n");
    }
    out.push_str("</section>\n");
    Ok(())
}

// ---------------------------------------------------------------------------
// 제외 이미지
// ---------------------------------------------------------------------------

fn excluded(ctx: &Ctx<'_, '_>, out: &mut String) {
    let p = ctx.p;
    out.push_str("<section class=\"excluded\" id=\"excluded\">\n<h2>제외 이미지</h2>\n<p class=\"desc\">사용자가 뺀 이미지와 프로그램이 분석하지 않은 이미지입니다. 이 이미지들의 값은 계산에 넣지 않았습니다.</p>\n");
    let list = p.excluded();
    if list.is_empty() {
        out.push_str("<p>뺀 이미지가 없습니다.</p>\n</section>\n");
        return;
    }
    out.push_str("<div class=\"tw\"><table class=\"exc\"><thead><tr>");
    for h in [
        "#",
        "파일",
        "조건",
        "시편",
        "사유",
        "설명",
        "뺀 시각",
        "빔 / 스테이지 기울기",
        "평균 절편 (nm, 계산에 넣지 않음)",
    ] {
        out.push_str(&th(h));
    }
    out.push_str("</tr></thead><tbody>");
    for im in list {
        let no = ctx.number.get(im.id.as_str()).copied().unwrap_or(0);
        let x = im.exclusion.clone().unwrap_or_else(|| Exclusion {
            kind: ExclusionKind::Unsupported,
            reason_code: "no_case".into(),
            reason: "CASE를 정하지 못해 분석하지 않음".into(),
            ..Exclusion::default()
        });
        let values = if im.parts.is_empty() {
            "-".to_string()
        } else {
            im.parts
                .iter()
                .map(|pt| {
                    let v = pt
                        .combined_nm
                        .map(|v| num::one(Unit::Nm, v).text(0))
                        .unwrap_or_else(|| "미산출".into());
                    if im.parts.len() > 1 {
                        format!("{} {v}", part_label(pt.position))
                    } else {
                        v
                    }
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        let _ = write!(
            out,
            "<tr><td>{no}</td>{}{}{}{}{}{}{}{}</tr>",
            td(&im.display_name()),
            td(&im.condition),
            td(im.case.map(specimen_label).unwrap_or("-")),
            td(x.reason_text()),
            td(if x.note.is_empty() { "-" } else { &x.note }),
            td(if x.at.is_empty() { "-" } else { &x.at }),
            td(&format!(
                "{} / {}",
                im.capture.beam.as_deref().unwrap_or("-"),
                num::degree_text(im.capture.stage_tilt_deg)
            )),
            td(&values)
        );
    }
    out.push_str("</tbody></table></div>\n</section>\n");
}

// ---------------------------------------------------------------------------
// 부록
// ---------------------------------------------------------------------------

fn appendix(ctx: &Ctx<'_, '_>, out: &mut String) {
    out.push_str("<section class=\"appendix\" id=\"appendix\">\n<h2>부록</h2>\n");
    definitions(out);
    methods(ctx, out);
    records(ctx, out);
    let h = &ctx.p.input.header;
    out.push_str("<section class=\"group\" id=\"program\">\n<h3>부록 4. 프로그램 버전</h3>\n<dl class=\"meta\">");
    for (k, v) in [
        ("프로그램 버전", h.program_version.as_str()),
        ("보고서를 만든 시각", h.created_at.as_str()),
    ] {
        let _ = write!(out, "<div><dt>{}</dt><dd>{}</dd></div>", e(k), e(v));
    }
    let _ = writeln!(
        out,
        "</dl>\n<p class=\"desc\">{}</p>\n</section>",
        e(texts::OFFLINE_NOTE)
    );
    out.push_str("</section>\n");
}

/// 값의 정의(Excel '부록' 시트와 같은 글).
fn definitions(out: &mut String) {
    out.push_str("<section class=\"group\" id=\"definitions\">\n<h3>부록 1. 값의 정의</h3>\n<dl class=\"defs\">");
    for (name, def) in texts::VALUE_DEFINITIONS {
        let _ = write!(out, "<dt>{}</dt><dd>{}</dd>", e(name), e(def));
    }
    out.push_str("</dl>\n</section>\n");
}

fn methods(ctx: &Ctx<'_, '_>, out: &mut String) {
    let p = ctx.p;
    out.push_str(
        "<section class=\"group methods\" id=\"methods\">\n<h3>부록 2. 분석 방법과 설정</h3>\n",
    );
    for (h, body) in texts::METHOD_PARAGRAPHS {
        let _ = writeln!(out, "<h4>{}</h4><p>{}</p>", e(h), e(body));
    }
    out.push_str("<h4>최소 면적 기준과 최소 다리 폭</h4><ul>");
    for cv in &p.cases {
        let s = &cv.settings.settings;
        let imgs = p.images_of(cv.case);
        let areas: Vec<f64> = imgs.iter().map(|i| i.pixel_w_nm * i.pixel_h_nm).collect();
        let n = f64::from(s.min_grain_area_px);
        let mut line = format!(
            "{}: 최소 grain 크기 {}화소",
            specimen_label(cv.case),
            s.min_grain_area_px
        );
        if let (Some(lo), Some(hi)) = (
            areas.iter().copied().reduce(f64::min),
            areas.iter().copied().reduce(f64::max),
        ) && n > 1.0
        {
            let (a0, a1) = (lo * n, hi * n);
            let d = |a: f64| 2.0 * (a / std::f64::consts::PI).sqrt();
            let t = num::set(Unit::Nm, &[a0, a1]);
            let dd = num::set(Unit::Nm, &[d(a0), d(a1)]);
            let _ = write!(
                line,
                ". 이 CASE 이미지의 화소 넓이로 {}~{} nm²(ECD {}~{} nm)보다 작은 조각은 이웃에 합쳤습니다",
                t.text(0),
                t.text(1),
                dd.text(0),
                dd.text(1)
            );
        } else if n <= 1.0 {
            line.push_str(" (작은 조각을 합치지 않음)");
        }
        let used: Vec<f64> = imgs
            .iter()
            .filter_map(|i| i.bond.as_ref())
            .map(|b| b.min_bridge_nm)
            .collect();
        let _ = write!(
            line,
            ". BIF 최소 다리 폭 설정값 {} nm",
            num::short(s.min_bridge_nm)
        );
        if let (Some(lo), Some(hi)) = (
            used.iter().copied().reduce(f64::min),
            used.iter().copied().reduce(f64::max),
        ) {
            let t = num::set(Unit::Nm, &[lo, hi]);
            if t.text(0) == t.text(1) {
                let _ = write!(
                    line,
                    "(실제로 쓴 값 {} nm: 비교 묶음의 가장 큰 픽셀 크기 3배보다 작으면 그 값으로 올림)",
                    t.text(0)
                );
            } else {
                let _ = write!(line, "(실제로 쓴 값 {}~{} nm)", t.text(0), t.text(1));
            }
        }
        line.push('.');
        let _ = write!(out, "<li>{}</li>", e(&line));
    }
    out.push_str("</ul>\n");
    let _ = writeln!(
        out,
        "<h4>숫자 표시 규칙</h4><p>{}</p>",
        e(texts::NUMBER_RULES)
    );
    let _ = writeln!(
        out,
        "<p>픽셀 크기 허용 비율: {} (같은 비교 묶음의 픽셀 크기 중앙값과 이 비율 이상 다르면 알림에 적음).</p>",
        e(&conf_label(p.compare.options.pixel_tolerance))
    );
    for cv in &p.cases {
        let s = &cv.settings.settings;
        let _ = write!(
            out,
            "<h4 id=\"settings-{}\">{} 분석 설정 ({})</h4>",
            cv.case.code(),
            e(specimen_label(cv.case)),
            e(&cv.version_label)
        );
        let changed_n = cv.vs_default.len();
        let _ = write!(
            out,
            "<p>{} 설정 지문: <code>{}</code></p>",
            e(&if changed_n == 0 {
                "모든 값이 처음 값입니다.".to_string()
            } else {
                format!("처음 값과 다른 항목이 {changed_n}개 있습니다('바꿈' 표시).")
            }),
            e(&s.fingerprint())
        );
        out.push_str("<div class=\"tw\"><table class=\"settings\"><thead><tr>");
        for h in ["구분", "이름", "설명", "쓴 값", "단위", "처음 값", "바뀜"] {
            out.push_str(&th(h));
        }
        out.push_str("</tr></thead><tbody>");
        for info in Settings::describe() {
            let v = s.get(info.key).map(|v| v.display()).unwrap_or_default();
            let base = info.default.display();
            let _ = write!(
                out,
                "<tr data-key=\"{}\">{}{}{}{}{}{}<td>{}</td></tr>",
                info.key,
                td(if info.tier == Tier::Core {
                    "핵심"
                } else {
                    "고급"
                }),
                td(info.name),
                td(info.description),
                tdn("value", &v),
                td(info.unit),
                td(&base),
                if v != base {
                    tag("warn", "바꿈")
                } else {
                    String::new()
                }
            );
        }
        out.push_str("</tbody></table></div>\n");
    }
    out.push_str("</section>\n");
}

fn case_source_text(im: &ImageRecord) -> String {
    let c = im.case.map(|c| c.label()).unwrap_or("-");
    match im.case_source {
        CaseSource::Auto => format!("{c} (자동)"),
        CaseSource::User => format!("{c} (사용자가 정함)"),
    }
}

fn angle_text(im: &ImageRecord) -> String {
    im.view_angle_deg.map_or_else(|| "미기록".into(), |v| format!("{v}°"))
}

fn tilt_text(im: &ImageRecord) -> String {
    if im.is_unanalyzed() {
        return "-".to_string();
    }
    let base = match im.tilt_correction {
        TiltCorrection::NotApplied => "장비 보정 없음".to_string(),
        TiltCorrection::Applied { angle_deg } => {
            format!("장비 보정 있음({})", num::degree_text(Some(angle_deg)))
        }
        TiltCorrection::AppliedByUser => "장비가 이미 보정함".to_string(),
        TiltCorrection::Unknown => "장비 보정 여부 미확인".to_string(),
    };
    let base = if im.tilt_source.is_empty() {
        base
    } else {
        format!("{base} · 근거: {}", im.tilt_source)
    };
    if let (Some(target), Some(device)) = (im.vertical_target, im.vertical_device) {
        format!("{base} · {} 관찰각 {} · 목표 ×{} ÷ 장비 ×{} = 적용 ×{}",
            im.view_angle_source, angle_text(im), num::short(target), num::short(device),
            num::short(im.vertical_scale))
    } else if (im.vertical_scale - 1.0).abs() > 1e-12 {
        format!("{base} · 세로 ×{}", num::short(im.vertical_scale))
    } else {
        base
    }
}

fn pixel_text(im: &ImageRecord) -> String {
    let ok = |v: f64| v.is_finite() && v > 0.0;
    if !(ok(im.pixel_w_nm) && ok(im.pixel_h_nm)) {
        return "-".to_string();
    }
    let w = num::short(im.pixel_w_nm);
    let h = num::short(im.pixel_h_nm);
    let src = match &im.pixel_source {
        PixelSource::Metadata if im.pixel_note.is_empty() => "장비 정보".to_string(),
        PixelSource::Metadata => format!("장비 정보 · {}", im.pixel_note),
        PixelSource::User { note } => {
            if note.is_empty() {
                "사용자 입력".to_string()
            } else {
                format!("사용자 입력: {note}")
            }
        }
    };
    if im.is_unanalyzed() {
        format!("{w} × {h} ({src} · 분석하지 않아 세로 보정 전 값)")
    } else if let Some(b) = im.pixel_base_nm.filter(|b| *b != im.pixel_h_nm) {
        format!("{w} × {h} ({src} · 세로 보정 전 {})", num::short(b))
    } else {
        format!("{w} × {h} ({src})")
    }
}

/// 스테이지 기울기 칸: 도 단위 값과 장비 정보 원문(단위 해석은 잠정).
fn stage_tilt_text(c: &CaptureInfo) -> String {
    let d = num::degree_text(c.stage_tilt_deg);
    match c.stage_tilt_raw.as_deref() {
        Some(raw) if !raw.is_empty() => format!("{d} ({raw})"),
        _ => d,
    }
}

fn file_text(im: &ImageRecord) -> String {
    let s = &im.source;
    let mut v = vec![format!(
        "{} {}×{} px, {}비트",
        s.format_label(),
        s.width,
        s.height,
        s.bits
    )];
    if let Some((lo, hi)) = s.converted_window {
        v.push(format!(
            "16비트→8비트({}~{}%)",
            num::short(lo),
            num::short(hi)
        ));
    }
    if s.pages > 1 {
        v.push(format!("{}쪽 중 첫 쪽만 분석", s.pages));
    }
    if s.databar_px > 0 {
        v.push(format!("데이터 바 {}px 잘라 냄", s.databar_px));
    }
    if let Some(d) = &s.duplicate_of {
        v.push(format!("같은 파일: {d}"));
    }
    v.join(" · ")
}

fn records(ctx: &Ctx<'_, '_>, out: &mut String) {
    let p = ctx.p;
    out.push_str(
        "<section class=\"group\" id=\"records\">\n<h3>부록 3. 이미지별 장비 정보·처리 기록</h3>\n",
    );
    let lines = status::record_lines(p);
    if !lines.is_empty() {
        out.push_str("<ul class=\"notices\">");
        for (_, msg, ids) in &lines {
            let _ = write!(out, "<li>{}", e(msg));
            if !ids.is_empty() {
                let names: Vec<String> = ids.iter().map(|id| label_of(ctx, id)).collect();
                let _ = write!(
                    out,
                    " <span class=\"ids\">해당 이미지: {}</span>",
                    e(&names.join(", "))
                );
            }
            out.push_str("</li>");
        }
        out.push_str("</ul>\n");
    }
    out.push_str("<div class=\"tw\"><table class=\"img info\"><thead><tr>");
    for h in [
        "#",
        "파일",
        "조건",
        "촬영 시각",
        "장비",
        "빔",
        "전압 / 전류",
        "스테이지 기울기 (장비 정보 원문, 잠정)",
        "CASE 판별",
        "장비 보정 · 세로 보정",
        "픽셀 크기 nm/px (출처)",
        "분석 영역",
        "접합선",
        "확인 기록",
        "원본 파일",
    ] {
        out.push_str(&th(h));
    }
    out.push_str("</tr></thead><tbody>");
    for im in p.analyzed.iter().chain(p.unanalyzed.iter()) {
        let no = ctx.number.get(im.id.as_str()).copied().unwrap_or(0);
        let c = &im.capture;
        let _ = write!(
            out,
            "<tr><td>{no}</td>{}{}{}{}{}{}{}{}{}{}{}{}{}{}</tr>",
            td(&im.display_name()),
            td(&im.condition),
            td(c.acquired_at.as_deref().unwrap_or("-")),
            td(c.instrument.as_deref().unwrap_or("-")),
            td(c.beam.as_deref().unwrap_or("-")),
            td(&format!(
                "{} / {}",
                num::voltage_text(c.voltage_v),
                num::current_text(c.current_a)
            )),
            td(&stage_tilt_text(c)),
            td(&case_source_text(im)),
            td(&tilt_text(im)),
            td(&pixel_text(im)),
            td(if im.is_unanalyzed() {
                "-"
            } else {
                im.region().label()
            }),
            td(im.line_label()),
            td(if im.review_note.is_empty() {
                "-"
            } else {
                &im.review_note
            }),
            td(&file_text(im))
        );
    }
    out.push_str("</tbody></table></div>\n</section>\n");
}
