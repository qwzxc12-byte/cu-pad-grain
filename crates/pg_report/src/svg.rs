//! 그래프(SVG)를 직접 만든다: 조건별 평균과 신뢰구간, ECD 분포(조건별 히스토그램, 같은 구간).
//!
//! - 결과는 결정적이다(좌표는 소수 1자리 글자로 쓴다).
//! - 축, 보기 좋은 눈금(1·2·5 × 10^k), 범례, 단위를 넣는다.
//! - 색에만 기대지 않는다: 조건은 x축 이름으로 구분하고, 평균·die 값·신뢰구간·기준선은 표식 모양과 선 종류가 다르다.
//!   흑백으로 인쇄해도 읽힌다.
//! - 모든 글자(조건 이름 등)는 이스케이프한다. 긴 이름은 줄여 쓰고 전체 이름은 `<title>`에 둔다.
//! - 반환한 글자는 `<svg ...>...</svg>` 하나이며 HTML 안에 그대로 넣거나 `.svg` 파일로 써도 열린다.
//!   프로그램 결과 화면도 같은 함수를 쓸 수 있다(서버가 만들어 화면에 보낸다).
//!
//! ```
//! use pg_report::svg::{MeansChart, MeansSeries, ValueKind, chart_condition_means};
//! let chart = MeansChart {
//!     title: "평균 절편 길이".into(),
//!     axis_label: "평균 절편 길이 (nm)".into(),
//!     kind: ValueKind::Nm,
//!     zero_based: false,
//!     conf_label: "95%".into(),
//!     series: vec![
//!         MeansSeries { name: "A".into(), mean: Some(410.0), ci: Some((395.0, 425.0)),
//!                       dies: vec![400.0, 410.0, 420.0], is_reference: true, note: String::new() },
//!         MeansSeries { name: "B".into(), mean: Some(450.0), ci: None,
//!                       dies: vec![450.0], is_reference: false, note: "die 1개".into() },
//!     ],
//! };
//! let svg = chart_condition_means(&chart);
//! assert!(svg.starts_with("<svg") && svg.ends_with("</svg>"));
//! ```

use pg_base::text::html_escape;

const INK: &str = "#192c2b";
const SOFT: &str = "#4a5a56";
const GRID: &str = "#d3ddd8";
const ACCENT: &str = "#176552";
const REF: &str = "#8a1f17";
const FONT: &str = "Malgun Gothic, Segoe UI, sans-serif";

/// 값의 종류(축 글자 표시).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ValueKind {
    /// 길이(nm). 그대로 그린다.
    #[default]
    Nm,
    /// 비율(0~1). 100을 곱해 %로 그린다.
    Percent,
    /// 단위 없는 비.
    Ratio,
}

impl ValueKind {
    fn scale(self, v: f64) -> f64 {
        match self {
            ValueKind::Percent => v * 100.0,
            _ => v,
        }
    }
}

/// 조건 하나의 평균과 신뢰구간.
#[derive(Debug, Clone, PartialEq)]
pub struct MeansSeries {
    /// 조건 이름.
    pub name: String,
    /// 조건 평균(없으면 "값 없음").
    pub mean: Option<f64>,
    /// 신뢰구간(하한, 상한). 없으면 그리지 않는다.
    pub ci: Option<(f64, f64)>,
    /// die별 값(작은 빈 동그라미로 그린다).
    pub dies: Vec<f64>,
    /// 기준 조건인지(이름 아래 "(기준)", 기준 평균에 점선).
    pub is_reference: bool,
    /// 이름 아래 덧붙일 짧은 글(예: "die 1개").
    pub note: String,
}

/// 조건별 평균과 신뢰구간 그래프.
#[derive(Debug, Clone, PartialEq)]
pub struct MeansChart {
    /// 그래프 제목.
    pub title: String,
    /// 세로축 이름(단위 포함, 예: "평균 절편 길이 (nm)").
    pub axis_label: String,
    /// 값의 종류.
    pub kind: ValueKind,
    /// 세로축을 0부터 그릴지.
    pub zero_based: bool,
    /// 신뢰수준 표시(범례에 쓴다, 예: "95%").
    pub conf_label: String,
    /// 조건들(그리는 순서대로).
    pub series: Vec<MeansSeries>,
}

/// 히스토그램 한 줄(조건 하나).
#[derive(Debug, Clone, PartialEq)]
pub struct HistSeries {
    /// 조건 이름.
    pub name: String,
    /// 값들(예: grain별 ECD, nm). 유한하고 0 이상인 값만 센다.
    pub values: Vec<f64>,
}

/// 조건별 히스토그램(같은 구간, 줄마다 한 조건). 세로는 그 조건 안의 비율(%)이다.
#[derive(Debug, Clone, PartialEq)]
pub struct HistogramChart {
    /// 그래프 제목.
    pub title: String,
    /// 가로축 이름(단위 포함, 예: "ECD (nm)").
    pub axis_label: String,
    /// 조건들(위에서 아래로).
    pub series: Vec<HistSeries>,
}

/// 좌표 글자(소수 1자리, -0 없음).
fn c(v: f64) -> String {
    if !v.is_finite() {
        return "0".to_string();
    }
    let r = (v * 10.0).round() / 10.0;
    if r == 0.0 {
        "0".to_string()
    } else if r.fract() == 0.0 {
        format!("{r:.0}")
    } else {
        format!("{r:.1}")
    }
}

fn nice_num(x: f64) -> f64 {
    if !(x.is_finite() && x > 0.0) {
        return 1.0;
    }
    let exp = x.log10().floor();
    let base = 10f64.powf(exp);
    let f = x / base;
    let nf = if f < 1.5 {
        1.0
    } else if f < 3.0 {
        2.0
    } else if f < 7.0 {
        5.0
    } else {
        10.0
    };
    nf * base
}

/// `lo`~`hi`를 덮는 보기 좋은 눈금(1·2·5 × 10^k 간격). `target`은 바라는 눈금 수(대략).
///
/// ```
/// assert_eq!(pg_report::svg::nice_ticks(3.0, 97.0, 6), vec![0.0, 20.0, 40.0, 60.0, 80.0, 100.0]);
/// ```
pub fn nice_ticks(lo: f64, hi: f64, target: usize) -> Vec<f64> {
    let (mut lo, mut hi) = if lo.is_finite() && hi.is_finite() {
        (lo.min(hi), lo.max(hi))
    } else {
        (0.0, 1.0)
    };
    if hi - lo <= f64::EPSILON * hi.abs().max(1.0) {
        let d = if lo.abs() > 0.0 { lo.abs() * 0.1 } else { 1.0 };
        lo -= d;
        hi += d;
    }
    let target = target.clamp(2, 20);
    let step = nice_num((hi - lo) / (target - 1) as f64);
    let start = (lo / step).floor();
    let end = (hi / step).ceil();
    let n = ((end - start).round() as i64).clamp(1, 60);
    let d = step_decimals(step);
    (0..=n)
        .map(|i| {
            let raw = (start + i as f64) * step;
            // 간격의 소수 자릿수로 다시 읽어 0.6000000000000001 같은 꼬리를 없앤다.
            let v: f64 = format!("{raw:.d$}").parse().unwrap_or(raw);
            if v == 0.0 { 0.0 } else { v }
        })
        .collect()
}

fn step_decimals(step: f64) -> usize {
    if !(step.is_finite() && step > 0.0) {
        return 0;
    }
    let d = -(step.log10().floor());
    if d > 0.0 { (d as usize).min(10) } else { 0 }
}

/// HTML 안에 넣는 SVG 글자를 따로 열 수 있는 `.svg` 파일 글자로 바꾼다(xmlns를 붙인다).
///
/// 보고서 HTML 안의 SVG에는 xmlns를 넣지 않는다(HTML에 주소 모양 글자를 남기지 않으려는 것이다).
pub fn to_standalone(svg: &str) -> String {
    match svg.strip_prefix("<svg ") {
        Some(rest) => format!("<svg xmlns=\"http://www.w3.org/2000/svg\" {rest}"),
        None => svg.to_string(),
    }
}

/// 눈금 간격에 맞는 소수 자릿수.
fn tick_decimals(ticks: &[f64]) -> usize {
    match ticks {
        [a, b, ..] => step_decimals(nice_num((b - a).abs())),
        _ => 0,
    }
}

fn tick_text(v: f64, d: usize) -> String {
    let s = format!("{v:.d$}");
    if s.trim_start_matches('-')
        .bytes()
        .all(|b| b == b'0' || b == b'.')
    {
        s.trim_start_matches('-').to_string()
    } else {
        s
    }
}

/// 히스토그램 구간: 0부터 `max`까지를 덮는 보기 좋은 폭과 구간 수.
pub fn histogram_bins(max: f64, target: usize) -> (f64, usize) {
    if !(max.is_finite() && max > 0.0) {
        return (1.0, 1);
    }
    let step = nice_num(max / target.clamp(1, 60) as f64);
    let n = (max / step).floor() as usize + 1;
    (step, n.clamp(1, 80))
}

/// 글자 폭 대략값(영문·숫자 1, 그 밖 2).
fn units(s: &str) -> usize {
    s.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum()
}

/// `max_units` 안으로 줄인 글자(넘치면 끝에 "…").
fn clip(s: &str, max_units: usize) -> String {
    if units(s) <= max_units {
        return s.to_string();
    }
    let mut out = String::new();
    let mut u = 0;
    for ch in s.chars() {
        let w = if ch.is_ascii() { 1 } else { 2 };
        if u + w + 1 > max_units {
            break;
        }
        out.push(ch);
        u += w;
    }
    out.push('…');
    out
}

fn esc(s: &str) -> String {
    html_escape(s)
}

/// 표식 모양(번호마다 다름).
fn marker(i: usize, x: f64, y: f64, r: f64, fill: &str) -> String {
    match i % 5 {
        0 => format!(
            "<circle cx=\"{}\" cy=\"{}\" r=\"{}\" fill=\"{fill}\" stroke=\"{INK}\" stroke-width=\"1\"/>",
            c(x),
            c(y),
            c(r)
        ),
        1 => format!(
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"{fill}\" stroke=\"{INK}\" stroke-width=\"1\"/>",
            c(x - r),
            c(y - r),
            c(2.0 * r),
            c(2.0 * r)
        ),
        2 => format!(
            "<path d=\"M{} {}L{} {}L{} {}Z\" fill=\"{fill}\" stroke=\"{INK}\" stroke-width=\"1\"/>",
            c(x),
            c(y - r * 1.2),
            c(x + r * 1.1),
            c(y + r * 0.8),
            c(x - r * 1.1),
            c(y + r * 0.8)
        ),
        3 => format!(
            "<path d=\"M{} {}L{} {}L{} {}L{} {}Z\" fill=\"{fill}\" stroke=\"{INK}\" stroke-width=\"1\"/>",
            c(x),
            c(y - r * 1.3),
            c(x + r * 1.3),
            c(y),
            c(x),
            c(y + r * 1.3),
            c(x - r * 1.3),
            c(y)
        ),
        _ => format!(
            "<path d=\"M{} {}L{} {}L{} {}Z\" fill=\"{fill}\" stroke=\"{INK}\" stroke-width=\"1\"/>",
            c(x),
            c(y + r * 1.2),
            c(x + r * 1.1),
            c(y - r * 0.8),
            c(x - r * 1.1),
            c(y - r * 0.8)
        ),
    }
}

fn svg_open(w: f64, h: f64, title: &str, out: &mut String) {
    out.push_str(&format!(
        "<svg class=\"chart\" viewBox=\"0 0 {} {}\" width=\"{}\" height=\"{}\" role=\"img\" font-family=\"{FONT}\" font-size=\"12\"><title>{}</title>",
        c(w),
        c(h),
        c(w),
        c(h),
        esc(title)
    ));
    out.push_str(&format!(
        "<rect x=\"0\" y=\"0\" width=\"{}\" height=\"{}\" fill=\"#ffffff\"/>",
        c(w),
        c(h)
    ));
}

fn text(x: f64, y: f64, anchor: &str, extra: &str, s: &str) -> String {
    // `extra`에 색이 있으면 기본 색을 넣지 않는다. 같은 속성이 두 번 들어가면 XML(따로 연 .svg,
    // <img>로 보인 SVG)로는 읽히지 않는다.
    let fill = if extra.contains(" fill=") {
        String::new()
    } else {
        format!(" fill=\"{INK}\"")
    };
    format!(
        "<text x=\"{}\" y=\"{}\" text-anchor=\"{anchor}\"{fill}{extra}>{}</text>",
        c(x),
        c(y),
        esc(s)
    )
}

/// 조건별 평균(채운 표식)과 신뢰구간(막대와 끝 가로선), die 값(작은 빈 동그라미)을 그린다.
pub fn chart_condition_means(chart: &MeansChart) -> String {
    let k = chart.kind;
    let n = chart.series.len().max(1);
    let band: f64 = if n > 6 { 92.0 } else { 120.0 };
    let (left, right, top, bottom) = (72.0, 20.0, 52.0, 66.0);
    let width = (left + band * n as f64 + right).max(440.0);
    let height = 330.0;
    let plot_w = width - left - right;
    let band = plot_w / n as f64;
    let plot_h = height - top - bottom;
    let mut out = String::with_capacity(4096);
    svg_open(width, height, &chart.title, &mut out);
    out.push_str(&text(
        left,
        20.0,
        "start",
        " font-weight=\"700\" font-size=\"14\"",
        &chart.title,
    ));
    // 범례.
    let ly = 38.0;
    let mut lx = left;
    out.push_str(&marker(0, lx + 5.0, ly - 4.0, 5.0, ACCENT));
    out.push_str(&text(lx + 14.0, ly, "start", "", "조건 평균"));
    lx += 82.0;
    out.push_str(&format!(
        "<path d=\"M{} {}V{}M{} {}H{}M{} {}H{}\" stroke=\"{INK}\" stroke-width=\"1.6\" fill=\"none\"/>",
        c(lx + 5.0),
        c(ly - 11.0),
        c(ly + 3.0),
        c(lx + 1.0),
        c(ly - 11.0),
        c(lx + 9.0),
        c(lx + 1.0),
        c(ly + 3.0),
        c(lx + 9.0)
    ));
    out.push_str(&text(
        lx + 14.0,
        ly,
        "start",
        "",
        &format!("{} 신뢰구간", chart.conf_label),
    ));
    lx += 112.0;
    out.push_str(&format!(
        "<circle cx=\"{}\" cy=\"{}\" r=\"3\" fill=\"none\" stroke=\"{SOFT}\" stroke-width=\"1.2\"/>",
        c(lx + 5.0),
        c(ly - 4.0)
    ));
    out.push_str(&text(lx + 14.0, ly, "start", "", "die 값"));
    lx += 64.0;
    if chart
        .series
        .iter()
        .any(|s| s.is_reference && s.mean.is_some())
    {
        out.push_str(&format!(
            "<path d=\"M{} {}H{}\" stroke=\"{REF}\" stroke-width=\"1.4\" stroke-dasharray=\"5 3\"/>",
            c(lx),
            c(ly - 4.0),
            c(lx + 18.0)
        ));
        out.push_str(&text(lx + 22.0, ly, "start", "", "기준 평균"));
    }

    // 값 범위.
    let mut vals: Vec<f64> = Vec::new();
    for s in &chart.series {
        vals.extend(s.mean.map(|v| k.scale(v)));
        if let Some((lo, hi)) = s.ci {
            vals.push(k.scale(lo));
            vals.push(k.scale(hi));
        }
        vals.extend(s.dies.iter().map(|&v| k.scale(v)));
    }
    vals.retain(|v| v.is_finite());
    let y0 = top + plot_h;
    if vals.is_empty() {
        out.push_str(&format!(
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"none\" stroke=\"{GRID}\"/>",
            c(left),
            c(top),
            c(plot_w),
            c(plot_h)
        ));
        out.push_str(&text(
            left + plot_w / 2.0,
            top + plot_h / 2.0,
            "middle",
            "",
            "표시할 값이 없습니다.",
        ));
        out.push_str("</svg>");
        return out;
    }
    let mut lo = vals.iter().copied().fold(f64::INFINITY, f64::min);
    let mut hi = vals.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let pad = ((hi - lo) * 0.08).max(hi.abs() * 0.01);
    if chart.zero_based {
        lo = lo.min(0.0);
        hi += pad;
    } else {
        let floor = if lo >= 0.0 { 0.0 } else { f64::NEG_INFINITY };
        lo = (lo - pad).max(floor);
        hi += pad;
    }
    let ticks = nice_ticks(lo, hi, 6);
    let t0 = ticks.first().copied().unwrap_or(0.0);
    let t1 = ticks.last().copied().unwrap_or(1.0);
    let span = if t1 > t0 { t1 - t0 } else { 1.0 };
    let y = |v: f64| y0 - (v - t0) / span * plot_h;
    let d = tick_decimals(&ticks);
    for &t in &ticks {
        let ty = y(t);
        out.push_str(&format!(
            "<path d=\"M{} {}H{}\" stroke=\"{GRID}\" stroke-width=\"1\"/>",
            c(left),
            c(ty),
            c(left + plot_w)
        ));
        out.push_str(&text(left - 6.0, ty + 4.0, "end", "", &tick_text(t, d)));
    }
    out.push_str(&format!(
        "<path d=\"M{} {}V{}H{}\" stroke=\"{INK}\" stroke-width=\"1\" fill=\"none\"/>",
        c(left),
        c(top),
        c(y0),
        c(left + plot_w)
    ));
    out.push_str(&format!(
        "<text transform=\"translate(16 {}) rotate(-90)\" text-anchor=\"middle\" fill=\"{INK}\">{}</text>",
        c(top + plot_h / 2.0),
        esc(&chart.axis_label)
    ));
    // 기준선.
    if let Some(r) = chart
        .series
        .iter()
        .find(|s| s.is_reference)
        .and_then(|s| s.mean)
    {
        out.push_str(&format!(
            "<path d=\"M{} {}H{}\" stroke=\"{REF}\" stroke-width=\"1.4\" stroke-dasharray=\"5 3\"/>",
            c(left),
            c(y(k.scale(r))),
            c(left + plot_w)
        ));
    }
    let max_units = ((band - 8.0) / 7.0).max(4.0) as usize;
    for (i, s) in chart.series.iter().enumerate() {
        let cx = left + band * (i as f64 + 0.5);
        out.push_str("<g>");
        out.push_str(&format!("<title>{}</title>", esc(&s.name)));
        // die 값.
        let mut dies: Vec<f64> = s
            .dies
            .iter()
            .map(|&v| k.scale(v))
            .filter(|v| v.is_finite())
            .collect();
        dies.sort_by(f64::total_cmp);
        let m = dies.len();
        let spacing = if m > 1 {
            (26.0 / (m - 1) as f64).min(6.0)
        } else {
            0.0
        };
        let dx = cx - 16.0;
        for (j, &v) in dies.iter().enumerate() {
            let off = (j as f64 - (m as f64 - 1.0) / 2.0) * spacing;
            out.push_str(&format!(
                "<circle cx=\"{}\" cy=\"{}\" r=\"3\" fill=\"none\" stroke=\"{SOFT}\" stroke-width=\"1.2\"/>",
                c(dx + off),
                c(y(v))
            ));
        }
        let mx = cx + 14.0;
        if let Some((a, b)) = s.ci {
            let (a, b) = (y(k.scale(a)), y(k.scale(b)));
            out.push_str(&format!(
                "<path d=\"M{} {}V{}M{} {}H{}M{} {}H{}\" stroke=\"{INK}\" stroke-width=\"1.6\" fill=\"none\"/>",
                c(mx),
                c(a),
                c(b),
                c(mx - 6.0),
                c(a),
                c(mx + 6.0),
                c(mx - 6.0),
                c(b),
                c(mx + 6.0)
            ));
        }
        match s.mean {
            Some(v) => out.push_str(&marker(i, mx, y(k.scale(v)), 5.5, ACCENT)),
            None => out.push_str(&text(
                cx,
                top + plot_h / 2.0,
                "middle",
                " font-size=\"11\"",
                "값 없음",
            )),
        }
        out.push_str(&text(
            cx,
            y0 + 18.0,
            "middle",
            "",
            &clip(&s.name, max_units),
        ));
        let mut line = y0 + 33.0;
        if s.is_reference {
            out.push_str(&text(
                cx,
                line,
                "middle",
                &format!(" fill=\"{REF}\" font-size=\"11\""),
                "(기준)",
            ));
            line += 14.0;
        }
        if !s.note.is_empty() {
            out.push_str(&text(
                cx,
                line,
                "middle",
                " font-size=\"11\"",
                &clip(&s.note, max_units),
            ));
        }
        out.push_str("</g>");
    }
    out.push_str("</svg>");
    out
}

/// 조건별 히스토그램(같은 구간)을 줄마다 그린다. 세로는 그 조건 안에서의 비율(%)이고, 모든 줄이 같은 세로 눈금을 쓴다.
pub fn chart_histograms(chart: &HistogramChart) -> String {
    let rows: Vec<(String, Vec<f64>)> = chart
        .series
        .iter()
        .map(|s| {
            (
                s.name.clone(),
                s.values
                    .iter()
                    .copied()
                    .filter(|v| v.is_finite() && *v >= 0.0)
                    .collect(),
            )
        })
        .collect();
    let (left, right, top, row_h, gap, bottom) = (170.0, 24.0, 44.0, 62.0, 14.0, 48.0);
    let plot_w = 520.0;
    let width = left + plot_w + right;
    let nrows = rows.len().max(1) as f64;
    let height = top + nrows * row_h + (nrows - 1.0).max(0.0) * gap + bottom;
    let mut out = String::with_capacity(8192);
    svg_open(width, height, &chart.title, &mut out);
    out.push_str(&text(
        16.0,
        20.0,
        "start",
        " font-weight=\"700\" font-size=\"14\"",
        &chart.title,
    ));
    out.push_str(&text(
        16.0,
        36.0,
        "start",
        &format!(" fill=\"{SOFT}\" font-size=\"11\""),
        "세로: 그 조건의 grain 가운데 비율(%). 모든 줄이 같은 구간과 같은 세로 눈금을 씁니다.",
    ));
    let max = rows
        .iter()
        .flat_map(|(_, v)| v.iter().copied())
        .fold(0.0_f64, f64::max);
    if rows.iter().all(|(_, v)| v.is_empty()) {
        out.push_str(&text(
            width / 2.0,
            top + row_h / 2.0,
            "middle",
            "",
            "표시할 grain이 없습니다.",
        ));
        out.push_str("</svg>");
        return out;
    }
    let (step, nb) = histogram_bins(max, 16);
    let mut fracs: Vec<Vec<f64>> = Vec::with_capacity(rows.len());
    let mut fmax = 0.0_f64;
    for (_, v) in &rows {
        let mut counts = vec![0u64; nb];
        for &x in v {
            let b = ((x / step).floor() as usize).min(nb - 1);
            if let Some(slot) = counts.get_mut(b) {
                *slot += 1;
            }
        }
        let total = v.len().max(1) as f64;
        let f: Vec<f64> = counts.iter().map(|&n| n as f64 / total * 100.0).collect();
        fmax = f.iter().copied().fold(fmax, f64::max);
        fracs.push(f);
    }
    let yt = nice_ticks(0.0, fmax.max(1.0), 3);
    let ytop = yt.last().copied().unwrap_or(100.0).max(1.0);
    let bw = plot_w / nb as f64;
    for (r, ((name, v), f)) in rows.iter().zip(&fracs).enumerate() {
        let base = top + (r as f64 + 1.0) * row_h + r as f64 * gap;
        out.push_str("<g>");
        out.push_str(&format!("<title>{}</title>", esc(name)));
        out.push_str(&text(
            left - 52.0,
            base - row_h / 2.0,
            "end",
            "",
            &clip(name, 16),
        ));
        out.push_str(&text(
            left - 52.0,
            base - row_h / 2.0 + 15.0,
            "end",
            &format!(" fill=\"{SOFT}\" font-size=\"11\""),
            &format!("grain {}개", v.len()),
        ));
        // 세로 눈금(맨 위 값과 0).
        let top_y = base - (row_h - 6.0);
        out.push_str(&format!(
            "<path d=\"M{} {}H{}\" stroke=\"{GRID}\" stroke-width=\"1\" stroke-dasharray=\"2 2\"/>",
            c(left),
            c(top_y),
            c(left + plot_w)
        ));
        out.push_str(&text(
            left - 6.0,
            top_y + 4.0,
            "end",
            " font-size=\"10\"",
            &format!("{}%", tick_text(ytop, tick_decimals(&yt))),
        ));
        out.push_str(&text(left - 6.0, base, "end", " font-size=\"10\"", "0"));
        for (b, &p) in f.iter().enumerate() {
            if p <= 0.0 {
                continue;
            }
            let hgt = p / ytop * (row_h - 6.0);
            out.push_str(&format!(
                "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"{ACCENT}\" stroke=\"{INK}\" stroke-width=\"0.5\"/>",
                c(left + b as f64 * bw + 0.5),
                c(base - hgt),
                c((bw - 1.0).max(0.5)),
                c(hgt)
            ));
        }
        out.push_str(&format!(
            "<path d=\"M{} {}H{}\" stroke=\"{INK}\" stroke-width=\"1\"/>",
            c(left),
            c(base),
            c(left + plot_w)
        ));
        out.push_str("</g>");
    }
    // 가로축.
    let x_end = step * nb as f64;
    let xt = nice_ticks(0.0, x_end, 7);
    let d = tick_decimals(&xt);
    let axis_y = height - bottom + 4.0;
    for &t in xt.iter().filter(|&&t| t <= x_end + step * 1e-9) {
        let x = left + t / x_end * plot_w;
        out.push_str(&format!(
            "<path d=\"M{} {}V{}\" stroke=\"{INK}\" stroke-width=\"1\"/>",
            c(x),
            c(axis_y - 4.0),
            c(axis_y + 2.0)
        ));
        out.push_str(&text(x, axis_y + 16.0, "middle", "", &tick_text(t, d)));
    }
    out.push_str(&text(
        left + plot_w / 2.0,
        axis_y + 34.0,
        "middle",
        "",
        &chart.axis_label,
    ));
    out.push_str("</svg>");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_are_nice_and_cover() {
        assert_eq!(nice_ticks(0.0, 1.0, 6), vec![0.0, 0.2, 0.4, 0.6, 0.8, 1.0]);
        assert!(to_standalone("<svg class=\"chart\"></svg>").starts_with("<svg xmlns="));
        let t = nice_ticks(380.0, 470.0, 6);
        assert!(t.first().unwrap() <= &380.0 && t.last().unwrap() >= &470.0);
        assert_eq!(tick_decimals(&t), 0);
        let t = nice_ticks(5.0, 5.0, 6);
        assert!(t.len() >= 2);
        let t = nice_ticks(f64::NAN, 1.0, 6);
        assert!(!t.is_empty());
        assert_eq!(tick_text(-0.0, 1), "0.0");
    }

    #[test]
    fn labels_are_escaped_and_clipped() {
        let chart = MeansChart {
            title: "<b>".into(),
            axis_label: "x".into(),
            kind: ValueKind::Percent,
            zero_based: true,
            conf_label: "95%".into(),
            series: vec![MeansSeries {
                name: "가나다라마바사아자차카타파하<&\"'".into(),
                mean: Some(0.2),
                ci: Some((0.1, 0.3)),
                dies: vec![0.15, 0.25],
                is_reference: true,
                note: String::new(),
            }],
        };
        let s = chart_condition_means(&chart);
        assert!(!s.contains("<b>"));
        assert!(s.contains("&lt;&amp;&quot;&#39;"));
        assert_eq!(s, chart_condition_means(&chart));
        let empty = HistogramChart {
            title: "t".into(),
            axis_label: "ECD (nm)".into(),
            series: vec![HistSeries {
                name: "A".into(),
                values: vec![],
            }],
        };
        assert!(chart_histograms(&empty).contains("표시할 grain이 없습니다."));
        assert_eq!(clip("abcdef", 4), "abc…");
    }

    /// 태그마다 같은 속성이 두 번 나오지 않는지(XML로 읽히는지) 본다.
    fn assert_no_duplicate_attributes(svg: &str) {
        for tag in svg.split('<').skip(1) {
            let body = tag.split('>').next().unwrap_or("");
            if body.starts_with('/') || body.starts_with('!') {
                continue;
            }
            let mut names: Vec<&str> = Vec::new();
            let mut rest = body;
            // 따옴표 안을 건너뛰며 `이름=` 을 모은다.
            while let Some(eq) = rest.find("=\"") {
                let name = rest[..eq].rsplit(' ').next().unwrap_or("");
                assert!(
                    !names.contains(&name),
                    "속성 {name}이 두 번 나옵니다: <{body}>"
                );
                names.push(name);
                let after = &rest[eq + 2..];
                let end = after.find('"').unwrap_or(after.len());
                rest = &after[(end + 1).min(after.len())..];
            }
        }
    }

    #[test]
    fn charts_are_valid_xml_attributes() {
        for kind in [ValueKind::Nm, ValueKind::Percent, ValueKind::Ratio] {
            let chart = MeansChart {
                title: "t".into(),
                axis_label: "x".into(),
                kind,
                zero_based: false,
                conf_label: "95%".into(),
                series: vec![
                    MeansSeries {
                        name: "A".into(),
                        mean: Some(0.4),
                        ci: Some((0.3, 0.5)),
                        dies: vec![0.35, 0.45],
                        is_reference: true,
                        note: "die 2개".into(),
                    },
                    MeansSeries {
                        name: "B".into(),
                        mean: None,
                        ci: None,
                        dies: vec![],
                        is_reference: false,
                        note: String::new(),
                    },
                ],
            };
            assert_no_duplicate_attributes(&to_standalone(&chart_condition_means(&chart)));
        }
        let hist = HistogramChart {
            title: "t".into(),
            axis_label: "ECD (nm)".into(),
            series: vec![
                HistSeries {
                    name: "A".into(),
                    values: vec![100.0, 200.0, 250.0],
                },
                HistSeries {
                    name: "B".into(),
                    values: vec![],
                },
            ],
        };
        assert_no_duplicate_attributes(&to_standalone(&chart_histograms(&hist)));
    }
}
