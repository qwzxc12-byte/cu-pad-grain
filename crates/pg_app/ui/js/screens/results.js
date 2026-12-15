// 3 결과: 조건별 표와 이미지별 표. 이미지 줄을 누르면 grain 경계를 겹친 그림을 보인다.
// 서버 단계 results. 꼴은 crates/pg_app/API.md 5절(GET /api/results).
//
// 분석이 끝나기 전에는 진행만 보이고, 끝나면(results_ready) 결과를 다시 읽는다.

import { h, clear } from "../lib/dom.js";
import { errorText } from "../lib/api.js";
import { reviewControls, reviewPanel } from "./results/review.js";
import { resultFigures } from "./results/figures.js";
import { openGrainEditor } from "./results/grain-editor.js";
import { sensitivityControls } from "./shared/edge-sensitivity.js";
import { imageNames } from "./shared/images.js";
import { angleSummary } from "./shared/fib-angle.js";

export const title = "3 결과";
export const help = [
    {
        title: "3 결과",
        items: [
            "평균 절편 길이: 시험선이 grain 경계와 만나는 사이의 평균 길이입니다(이미지마다 낸 값의 평균).",
            "절편 신뢰구간은 조건 평균의 불확도를 나타냅니다. 산출 가능한 Die가 1개이면 구간은 없습니다.",
            "조건 차이 요약에서 평균 절편 길이, 평균 ECD, 면적 가중 ECD를 선택할 수 있습니다. 아래 상세 결과와 저장 파일에는 세 지표가 모두 들어갑니다.",
            "조건 차이는 비교할 값에서 기준값을 뺀 값입니다. 기준 조건은 ROI 확인에서 선택합니다. 같은 CASE와 부위끼리 비교하며, 차이의 95% 구간이 0을 포함하면 방향을 확정하기 어렵습니다.",
            "ASTM 번호: ASTM E112 grain size 번호 G입니다. 클수록 grain이 작습니다.",
            "평균 ECD는 결정립과 같은 면적을 가진 원의 지름을 결정립마다 구해 개수로 평균합니다.",
            "면적 가중 ECD는 각 결정립의 지름에 해당 면적 비중을 곱해 더합니다. 두 평균 모두 잘린 결정립은 제외합니다. 조건별 값은 사진별 결과를 한 장씩 같은 비중으로 평균합니다.",
            "한 조건에 CASE 1과 CASE 2가 섞여 있으면 줄을 나눠 따로 셉니다.",
            "접합선 칸은 자동 / 미확인 후보 / 자동 후보 확인 / 직접 위치 수정 장수이고, 미확인 이미지가 있으면 이름을 함께 보입니다.",
            "BIF·GPD·void 수·IVL은 joint void + 결정 size 분석에서만 나옵니다. 접합선이 없는 이미지는 결정 size(전체)만 나옵니다.",
            "계면 void: 접합선에 닿은 확정 void 수입니다(IVL에 듭니다). 주변 pore: 접합선 둘레에서 찾았지만 접합선에서 떨어진 확정 void 수입니다(IVL에 들지 않습니다).",
            "IVL: 접합선 길이 가운데 계면 void가 놓인 비율입니다. '잠정'은 void를 다 보지 못한 구간이 있다는 뜻입니다.",
            "이미지 줄을 누르거나 Enter를 눌러 원본과 경계를 비교합니다. 중간 그림이 있는 분석에서만 [결정립 분할 과정 보기]가 열립니다.",
            "ECD에 쓴 결정립 수는 ROI 경계에서 잘린 결정립을 제외한 수입니다. 자동으로 찾은 전체 영역 수와 다를 수 있습니다.",
            "수동 세기는 방향별 시험선 수를 고르고, 각 선에서 교차점이 없어도 확인합니다. 같은 CASE·부위·시험선 수끼리 대조합니다.",
            "다른 조건이나 분석 설정으로 바꾸기 전에 [대조 기록 JSON 저장]으로 상세 개수를 보관하세요."
        ]
    }
];

let S = null;

export async function mount(container, ctx) {
    S = { ctx, root: container, res: null, request: null, settingsKey: null, selected: null, figures: null };
    build();
    ctx.subscribe((v) => onView(v || {}));
    await onView(ctx.store.get() || {});
}

export function unmount() {
    if (!S) return;
    // 그림 주소를 놓기 전에 화면에서 먼저 뗀다(뗀 뒤 놓아야 브라우저가 놓은 주소를 다시 읽으려 하지 않는다).
    S.root.remove();
    S.request?.abort();
    releaseFigures();
    S = null;
}

function build() {
    const { ui } = S.ctx;
    S.reportBtn = ui.button("보고서 만들기", () => S.ctx.go("report"), { kind: "primary", size: "big", icon: "arrowRight" });
    S.reportBtn.disabled = true;
    S.sensitivity = sensitivityControls(S.ctx);
    S.head = ui.screenHeader({ title: "3 결과", lead: "이미지별 결과에서 사진을 골라 원본과 검출 경계를 비교하고 같은 시험선에서 수동으로 대조하세요.", actions: [S.sensitivity.el, S.reportBtn] });
    S.body = h("div", { class: "res-body" });
    S.root.append(S.head, S.body);
}

async function onView(v) {
    if (!S) return;
    const ready = v.results_ready === true;
    if (v.stage !== "results") return;
    S.sensitivity.update(v);
    const key = JSON.stringify([v.result_version, v.edge_sensitivity || {}]);
    if (!ready || S.settingsKey !== key) {
        S.settingsKey = key;
        S.request?.abort();
        S.request = null;
        if (S.res) {
            S.reopenProcess = S.viewHost?.querySelector(".res-process")?.open;
        }
        S.res = null;
        paintWaiting(v);
    }
    if (!ready) return;
    if (!S.res) await load();
}

async function load() {
    if (!S || S.request) return;
    const state = S;
    const request = new AbortController();
    state.request = request;
    try {
        const version=state.ctx.store.get().result_version;
        const r = await state.ctx.api.get("/api/results", { signal: request.signal, headers:{"X-Result-Version":String(version)} });
        if (S !== state || state.request !== request) return;
        if (r && r.ready && JSON.stringify([version, r.edge_sensitivity || {}]) === state.settingsKey) {
            S.version = version;
            S.res = r;
            paint();
        } else {
            paintWaiting(S.ctx.store.get() || {}, r);
            state.request = null;
            await state.ctx.store.refresh();
        }
    } catch (err) {
        if (S === state && !request.signal.aborted) {
            state.res=null;
            state.reportBtn.disabled=true;
            clear(S.body);
            S.body.appendChild(S.ctx.ui.notice({ tone: "error", title: "결과를 읽지 못했습니다", body: errorText(err), actions: [S.ctx.ui.button("다시 읽기", async () => { await state.ctx.store.refresh(); if(!state.res)await load(); })] }));
        }
    } finally {
        if (state.request === request) state.request = null;
    }
}

// 좁은 화면에서도 조건·차이·구간을 한 번에 읽을 수 있게 한다.
function comparisonSummary(conds) {
    const options = [
        {value:"intercept", label:"평균 절편 길이"},
        {value:"ecd", label:"평균 ECD"},
        {value:"area_weighted_ecd", label:"면적 가중 ECD"}
    ];
    const entries = conds.flatMap(c => (c.parts || []).filter(p => p.comparison).map(p => ({
        x:p.comparison, label:[c.case_label,p.label].filter(Boolean).join(" · ")
    })));
    const box = h("div", {class:"res-comparisons"});
    if (!entries.length) return box;
    const rows = h("div", {"aria-live":"polite"});
    function show(key) {
        S.diffMetric = key;
        rows.replaceChildren(...entries.map(({x,label}) => {
            const d = x[key];
            const note = !d ? "두 조건에서 이 지표를 모두 산출할 수 없습니다."
                : !d.ci ? "신뢰구간을 계산할 독립 표본이 부족합니다."
                : x.conf+" 구간 "+minus(d.ci)+" nm · "+(d.contains_zero?"0 포함":"0 미포함");
            return h("div", {class:"res-contrast"},
                h("strong", {text:x.condition+" − "+x.reference+" · "+label}),
                h("span", {text:d ? minus(d.text)+" nm" : "미산출"}), h("small", {text:note}));
        }));
    }
    show(S.diffMetric || "intercept");
    const method = S.ctx.ui.radioGroup({label:"비교 지표", segmented:true,
        options, value:S.diffMetric, onChange:show});
    box.append(S.ctx.ui.section({title:"조건 차이", actions:[method.el],
        lead:"구간에 0이 포함되면 차이의 방향을 확정하기 어렵습니다."}, rows));
    return box;
}

function paintWaiting(v, r) {
    const { ui } = S.ctx;
    S.reportBtn.disabled = true;
    const p = v.progress || {};
    const total = p.total || (r && r.total) || 0;
    const done = p.total ? p.done : (r && r.done) || 0;
    let box = S.body.querySelector(".res-wait");
    if (!box) {
        releaseFigures();
        clear(S.body);
        S.waitBar = ui.progressBar({ label: "분석 진행", max: Math.max(1, total) });
        box = h("div", { class: "res-wait" }, h("p", { class: "res-wait-title", text: "분석하고 있습니다" }), S.waitBar.el,
            h("p", { class: "ui-muted", text: "끝나면 결과가 저절로 나옵니다. 이미지 수에 따라 몇 분 걸릴 수 있습니다." }));
        S.body.appendChild(ui.section({}, box));
    }
    if (total > 0) {
        S.waitBar.setMax(total);
        S.waitBar.set(done, total + "장 중 " + done + "장 끝");
    } else {
        S.waitBar.indeterminate(p.message || "준비 중");
    }
    // 진행이 멈췄는데 결과가 아직 없으면(드문 경우) 한 번 더 읽어 본다.
    if (!p.running && v.results_ready !== true) setTimeout(() => { if (S && !S.res) S.ctx.store.refresh().catch(() => {}); }, 1500);
}

// ── 결과 ──
function paint() {
    const { ui } = S.ctx;
    const r = S.res;
    const ok = r.images.filter(im=>im.state.state==="done").length;
    S.reportBtn.disabled = !ok;
    clear(S.body);
    const conds = Array.isArray(r.conditions) ? r.conditions : [];
    const imgs = Array.isArray(r.images) ? r.images : [];
    S.names = imageNames(imgs);
    const anyJoint = conds.some((c) => c.analysis === "joint");
    S.multi = new Set(conds.map((c) => c.name)).size > 1;
    const kinds = new Set(conds.map(kindText));
    const kindLine = kinds.size === 1 ? Array.from(kinds)[0] : "";

    const excluded=imgs.filter(im=>!im.included).length;
    const missing=imgs.length-excluded-ok;
    const unverified=imgs.filter(im=>im.included&&(im.scale_note||im.line?.pending||im.unchecked?.length)).length;
    const summary = "측정 완료 "+ok+"장 · 미산출 "+missing+"장 · 제외 "+excluded+"장";
    S.body.append(h("div",{class:"res-counts",role:"status"},
        h("strong",{text:summary}),
        h("span",{text:"결과 기록 "+S.version}),
        h("span",{text:!ok?"실패 사유를 확인한 뒤 다시 분석하세요. 보고서로 저장할 값이 없습니다.":
            (unverified?"검토가 필요한 사진 "+unverified+"장 · ":"")+"독립 Die당 한 장을 기준으로 비교합니다."})));
    if (r.changes) S.body.append(h("details", {class:"res-history"},
        h("summary", {text:r.changes.split("\n")[0]}), h("p", {text:r.changes.split("\n").slice(1).join("\n")})));
    if(S.multi)S.body.append(comparisonSummary(conds));
    if(ok)S.body.append(reviewPanel(S.ctx, S.version));
    S.body.appendChild(ui.section({ title: "조건별 결과", lead: kindLine || null }, conditionTable(conds, anyJoint, kinds.size > 1)));

    S.viewHost = h("div", { class: "res-view" });
    S.caseMixed = new Set(conds.map((c) => c.case || "")).size > 1;
    S.imgTable = imageTable(imgs, anyJoint);
    S.body.appendChild(ui.section({ title: "이미지별 결과" },
        h("div", { class: "res-images" }, h("div", { class: "res-images-table" }, S.imgTable), S.viewHost)));
    const first = imgs.find((im) => im.ref === S.selected && im.state?.state === "done")
        || imgs.find((im) => im.state?.state === "done");
    if (first) {
        select(first.ref);
        const process = S.viewHost.querySelector(".res-process");
        if (S.reopenProcess && process) process.open = true;
        S.reopenProcess = false;
    } else {
        S.viewHost.appendChild(h("p", { class: "ui-muted", text: "볼 수 있는 그림이 없습니다." }));
    }
}

function val(x) {
    return x && typeof x.text === "string" && x.text ? x.text : "—";
}

// 시편 · 분석 글자. CASE를 정하지 못한 줄은 분석이 없다.
function kindText(c) {
    return c.analysis_label ? c.case_label + " · " + c.analysis_label : c.case_label;
}

// 장수 글자: 계산에 쓰는 장수, 그 가운데 값이 없는 장수, 뺀 장수.
function imagesText(c) {
    const failed = (c.n_images || 0) - (c.n_measured === undefined ? c.n_images || 0 : c.n_measured);
    const extra = [];
    if (failed > 0) extra.push("실패 " + failed);
    if (c.n_excluded) extra.push("뺀 " + c.n_excluded);
    return (c.n_images || 0) + (extra.length ? " (" + extra.join(", ") + ")" : "");
}

// 조건 이름 아래 붙이는 글: CASE를 사용자가 정했는지, 장비 보정을 모르는지.
function condNote(c) {
    const out = [];
    if (c.case_by_user) out.push("CASE 사용자가 정함 " + c.case_by_user + "장");
    if (c.n_unverified) out.push("장비 보정 여부 미확인 " + c.n_unverified + "장");
    return out.join(" · ");
}

// 접합선 출처 장수: 자동 / 확인 안 한 후보 / 확인 / 수동.
function lineText(b) {
    const l = b && b.line_counts;
    return l ? [l.auto, l.candidate, l.confirmed, l.manual].join(" / ") : "—";
}

// 확인하지 않은 접합선: "미확인 1/3장: 예시_B_2.tif". 없으면 빈 글자.
function reviewText(r, names) {
    if (!r || !r.pending) return "";
    const list = names && Array.isArray(r.images) ? ": " + r.images.map((x) => x.file_name || x.ref).join(", ") : "";
    return "미확인 " + r.pending + "/" + r.total + "장" + list;
}

function minus(t) {
    return String(t).replace(/-/g, "−");
}

// 값과 그 아래 짧은 줄들을 한 칸에.
function cell(value, lines, cls, attrs) {
    return h("td", Object.assign({ class: ["is-num", cls] }, attrs || {}), h("span", { class: "res-val", text: value === "" || value === null || value === undefined ? "—" : String(value) }),
        (lines || []).filter((x) => x && x.text).map((x) => h("span", { class: ["res-sub", x.warn && "is-warn"], text: x.text })));
}

// 부위의 장수: 값이 없는 이미지가 있으면 함께 적는다.
function partN(p) {
    if (!p) return "";
    return p.n + (p.n_missing ? " (값 없음 " + p.n_missing + ")" : "");
}

// 차이 한 줄: 지표, 차이, 차이의 구간, 0 포함, die 수.
function diffRow(name, cmp, d, n, nRef) {
    const unit = d && d.unit ? (d.unit === "nm" ? " nm" : d.unit) : "";
    const count = (x) => (x === null || x === undefined ? "—" : x);
    return h("tr", {}, h("th", { scope: "row", text: name }),
        h("td", { class: "is-num res-diff-val", text: d ? minus(d.text) + unit : "낼 수 없음" }),
        h("td", { class: "is-num", text: d && d.ci ? minus(d.ci) + unit : "미산출" }),
        h("td", { text: !d || d.contains_zero === null || d.contains_zero === undefined ? "—" : d.contains_zero ? "0 포함" : "0 미포함" }),
        h("td", { class: "is-num", text: count(n) + " · " + count(nRef) }));
}

// 조건 줄 아래의 차이 칸: 같은 조건·CASE·부위의 기준 대비 차이와 주의할 점.
function diffBlock(c) {
    // 접합선이 없는 사진은 '전체'로 집계되므로 위·아래 pad와 기준이 다를 수 있다.
    const groups = new Map();
    function rowsFor(x) {
        const key = JSON.stringify([x.condition, x.reference, x.conf]);
        if (!groups.has(key)) groups.set(key, { comparison:x, rows:[] });
        return groups.get(key).rows;
    }
    const notes = [];
    const joint = c.analysis === "joint";
    for (const p of Array.isArray(c.parts) ? c.parts : []) {
        const x = p.comparison;
        const at = joint ? p.label + " " : "";
        if (!x) {
            if (p.no_comparison) notes.push(at + p.no_comparison);
            continue;
        }
        rowsFor(x).push(diffRow(at + "평균 절편 길이", x, x.intercept, x.n, x.n_ref),
            diffRow(at + "평균 ECD", x, x.ecd, x.ecd_n, x.ecd_n_ref),
            diffRow(at + "면적 가중 ECD", x, x.area_weighted_ecd, x.area_weighted_ecd_n, x.area_weighted_ecd_n_ref));
        for (const t of x.notes || []) notes.push(at + t);
    }
    const b = c.bond;
    const y = b && b.comparison;
    if (y) {
        rowsFor(y).push(diffRow("BIF", y, y.bif, y.n, y.n_ref), diffRow("GPD", y, y.gpd, y.gpd_n, y.gpd_n_ref));
        if (b.accuracy_note) notes.push("BIF·GPD: " + b.accuracy_note);
        const pend = [[y.condition, reviewText(y.review)], [y.reference, reviewText(y.review_ref)]].filter((z) => z[1]).map((z) => z[0] + " " + z[1]);
        if (pend.length) notes.push("BIF·GPD: 접합선 " + pend.join(", "));
        for (const t of y.notes || []) notes.push(t);
    } else if (b && b.no_comparison) {
        notes.push("접합면: " + b.no_comparison);
    }
    if (!groups.size && !notes.length) return null;
    return h("div", { class: "res-diff" },
        Array.from(groups.values(), ({comparison:x, rows}) => h("div", {},
            h("p", { class: "res-diff-title", text: x.reference + " 기준 차이 (" + x.condition + " − " + x.reference + ")" }),
            h("table", { class: "res-diff-table" },
                h("thead", {}, h("tr", {}, th("지표"), th("차이", true), th("차이의 " + x.conf + " 구간", true), th("0 포함 여부"), th("Die 수 (" + x.condition + " · " + x.reference + ")", true))),
                h("tbody", {}, rows)))),
        notes.length ? h("ul", { class: "res-diff-notes" }, Array.from(new Set(notes)).map((t) => h("li", { text: t }))) : null);
}

// 접합면 지표(BIF·GPD) 아래에 붙일 신뢰구간.
function bondLines(b, key) {
    const ci = b && b[key + "_ci"];
    return ci ? [{ text: minus(ci) + (key === "bif" ? "%" : "") }] : [];
}

// IVL 글자: 값이 없으면 "—", 잠정이면 뒤에 "잠정".
function ivlText(b) {
    if (!b || !b.ivl || !b.ivl.text) return "—";
    return b.ivl.text + (b.ivl_provisional ? " 잠정" : "");
}

function countText(n) {
    return Number.isFinite(n) ? String(n) : "—";
}

function th(text, num) {
    return h("th", { scope: "col", class: num && "is-num", text });
}

function td(text, num, extra) {
    const el = h("td", { class: [num && "is-num", extra] });
    if (text instanceof Node) el.appendChild(text);
    else el.textContent = text === null || text === undefined || text === "" ? "—" : String(text);
    return el;
}

function ecdCell(p, key) {
    const n = p?.[key + "_n"];
    const ci = p?.[key + "_ci"];
    return cell(val(p?.[key]), [
        {text:Number.isInteger(n) ? "산출 " + n + " Die" : ""},
        {text:ci ? "95% 구간 " + ci : ""}
    ]);
}

function conditionTable(conds, anyJoint, showKind) {
    const showPart = anyJoint;
    const head = h("tr", {}, th("조건"), showKind ? th("시편 · 분석") : null, th("대상 장수", true), showPart ? th("위치") : null, th("절편 산출 Die 수", true),
        th("평균 절편 길이 (nm)", true), th("절편 신뢰구간 (nm)", true), th("ASTM 번호", true),
        th("평균 ECD (nm)", true), th("면적 가중 ECD (nm)", true),
        anyJoint ? [th("BIF (%)", true), th("GPD", true), th("계면 void", true), th("주변 pore", true), th("IVL (%)", true), th("접합선", true)] : null);
    const body = h("tbody");
    for (const c of conds) {
        const parts = Array.isArray(c.parts) && c.parts.length ? c.parts : [null];
        const allReference = parts.every(p => p?.is_reference);
        const span = String(parts.length);
        parts.forEach((p, i) => {
            const tr = h("tr", { class: i === 0 && "is-first" });
            if (i === 0) {
                const note = condNote(c);
                tr.appendChild(h("th", { scope: "row", rowspan: span, class: "res-cond" }, h("span", { text: c.name }),
                    S.multi && allReference ? h("span", { class: "res-img-cond", text: "차이의 기준" }) : null,
                    note ? h("span", { class: "res-img-note", text: note }) : null));
                if (showKind) tr.appendChild(h("td", { rowspan: span, text: kindText(c) }));
                tr.appendChild(h("td", { rowspan: span, class: "is-num", text: imagesText(c) }));
            }
            if (showPart) tr.appendChild(td(p ? p.label+(S.multi && p.is_reference && !allReference ? " · 기준" : "") : ""));
            tr.appendChild(td(partN(p), true));
            tr.append(cell(p ? val(p.intercept) : "", [], "res-main"), td(p ? p.intercept_ci : "", true), td(p ? val(p.astm) : "", true),
                ecdCell(p, "ecd"), ecdCell(p, "area_weighted_ecd"));
            if (anyJoint && i === 0) {
                const b = c.bond;
                tr.append(
                    cell(b ? val(b.bif) : "—", bondLines(b, "bif"), null, { rowspan: span }),
                    cell(b ? val(b.gpd) : "—", bondLines(b, "gpd"), null, { rowspan: span }),
                    h("td", { rowspan: span, class: "is-num", text: countText(b && b.void_count) }),
                    h("td", { rowspan: span, class: "is-num", text: countText(b && b.pore_count) }),
                    h("td", { rowspan: span, class: "is-num", text: ivlText(b) }),
                    cell(lineText(b), b ? [{ text: reviewText(b.review, true), warn: true }] : [], null, { rowspan: span }));
            }
            body.appendChild(tr);
        });
        const diff = S.multi ? diffBlock(c) : null;
        if (diff) body.appendChild(h("tr", { class: "res-diff-row" }, h("td", { colspan: String(head.children.length) }, diff)));
    }
    return h("div", { class: "ui-table-wrap", tabIndex:0, role:"region", "aria-label":"조건별 측정표 · 좌우로 이동" }, h("table", { class: "ui-table res-table" }, h("thead", {}, head), body));
}

function imageTable(imgs, anyJoint) {
    const head = h("tr", {}, th("이미지"), anyJoint ? th("위치") : null, th("평균 절편 길이 (nm)", true), th("ASTM 번호", true), th("평균 ECD (nm)", true),
        th("면적 가중 ECD (nm)", true),
        anyJoint ? [th("BIF (%)", true), th("GPD", true), th("계면 void", true), th("주변 pore", true), th("IVL (%)", true), th("접합선")] : null);
    const body = h("tbody");
    S.rowsByRef = new Map();
    for (const im of imgs) {
        const st = im.state || {};
        const done = st.state === "done";
        const parts = done && Array.isArray(im.parts) && im.parts.length ? im.parts : [null];
        const span = String(parts.length);
        const rows = [];
        const note = noteOf(im);
        parts.forEach((p, i) => {
            const tr = h("tr", { class: [!done && "is-dim", i === 0 && "is-first"], dataset: { ref: im.ref } });
            if (i === 0) {
                tr.appendChild(h("th", { scope: "row", rowspan: span, class: "res-img" },
                    h("span", { class: "res-img-name", text: S.names.get(im.ref) + (im.die_id ? " · Die "+im.die_id : "") }),
                    h("span", { class: "res-img-cond", text: im.condition_name + (S.caseMixed ? " · " + (im.case_label || "CASE 미정") : "") }),
                    angleSummary(im) ? h("span", { class: "res-img-cond", text:angleSummary(im) }) : null,
                    note ? h("span", { class: ["res-img-note", !done && "is-out"], text: note }) : null));
            }
            if (!done) {
                if (i === 0) tr.appendChild(h("td", { colspan: String(head.children.length - 1), class: "res-out", text: outText(im) }));
            } else {
                if (anyJoint) tr.appendChild(td(p ? p.label : ""));
                tr.append(td(p ? val(p.intercept) : "", true, "res-main"), td(p ? val(p.astm) : "", true),
                    td(val(p?.ecd), true), td(val(p?.area_weighted_ecd), true));
                if (anyJoint && i === 0) {
                    const b = im.bond;
                    tr.append(
                        h("td", { rowspan: span, class: "is-num", text: b ? val(b.bif) : "—" }),
                        h("td", { rowspan: span, class: "is-num", text: b ? val(b.gpd) : "—" }),
                        h("td", { rowspan: span, class: "is-num", text: countText(b && b.void_count) }),
                        h("td", { rowspan: span, class: "is-num", text: countText(b && b.pore_count) }),
                        h("td", { rowspan: span, class: "is-num", text: ivlText(b) }),
                        h("td", { rowspan: span, class: ["res-line", im.line && im.line.pending && "is-warn"], text: lineName(im) }));
                }
            }
            if (done) {
                tr.classList.add("is-click");
                tr.addEventListener("click", () => select(im.ref));
                if (i === 0) {
                    tr.tabIndex = 0;
                    tr.addEventListener("keydown", (e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); select(im.ref); } });
                }
            }
            rows.push(tr);
            body.appendChild(tr);
        });
        S.rowsByRef.set(im.ref, rows);
    }
    return h("div", { class: "ui-table-wrap", tabIndex:0, role:"region", "aria-label":"이미지별 측정표 · 행에서 Enter로 보기" }, h("table", { class: "ui-table ui-table--compact res-table res-table--images" }, h("thead", {}, head), body));
}

// 이미지의 접합선 칸: 서버가 준 이름(화면·HTML·Excel이 같다).
function lineName(im) {
    if (im.line) return im.line.label;
    return im.bond_note ? "접합선 없음" : "—";
}

function noteOf(im) {
    const out = [];
    if (im.bond_note) out.push(im.bond_note);
    if (im.cut_edges) out.push("Cu 내부를 자른 변 " + im.cut_edges + "개");
    if (im.case_by_user) out.push("CASE 사용자가 정함");
    if (im.scale_note) out.push(im.scale_note);
    const u = Array.isArray(im.unchecked) ? im.unchecked : [];
    if (u.length) out.push("확인 안 함: " + u.join(", "));
    return out.join(" · ");
}

function outText(im) {
    if (im.excluded) return "뺀 이미지: " + (im.excluded.reason || "");
    const st = im.state || {};
    if (st.state === "failed") return "분석하지 못했습니다" + (st.message ? ": " + st.message : ".");
    return st.message || "결과 없음";
}

// ── 그림 ──
function releaseFigures() {
    if (S.figures) S.figures.destroy();
    S.figures = null;
}

function select(ref) {
    if (!S) return;
    const im = (S.ctx.store.get().images || []).find((x) => x.ref === ref);
    const result = S.res.images.find((x) => x.ref === ref);
    if (!im || !result || result.state.state !== "done") return;
    S.selected = ref;
    for (const [key, rows] of S.rowsByRef) {
        for (const tr of rows) {
            tr.classList.toggle("is-selected", key===ref);
            if (key===ref)tr.setAttribute("aria-current","true");
            else tr.removeAttribute("aria-current");
        }
    }
    releaseFigures();
    clear(S.viewHost);
    const figure = resultFigures(S.ctx, im, result, S.version);
    S.figures = figure;
    const metrics = h("dl", { class: "res-selected-metrics" });
    const metric = (label, text) => metrics.appendChild(h("div", {}, h("dt", { text: label }), h("dd", { text })));
    for (const p of result.parts) {
        metric(p.label + " 평균 절편 (nm)", val(p.intercept));
        metric(p.label + " 평균 ECD (nm)", val(p.ecd));
        metric(p.label + " 면적 가중 ECD (nm)", val(p.area_weighted_ecd));
        metric(p.label + " ECD에 쓴 결정립 수", countText(p.grain_count));
        if (p.uncut_area_nm2 > 0) metric(p.label + " ECD에 쓴 면적 (nm²)", Number(p.uncut_area_nm2.toPrecision(6)).toLocaleString("ko-KR", {maximumSignificantDigits:6}));
    }
    if (angleSummary(result)) metric("FIB 세로 보정", angleSummary(result));
    if (result.bond) {
        const b = result.bond;
        const provisional = b.provisional || (result.line && result.line.pending) ? " · 잠정" : "";
        metric("BIF (%)", val(b.bif) + provisional);
        metric("GPD", val(b.gpd) + provisional);
        metric("IVL (%)", ivlText(b));
        metric("접합선", lineName(result));
    }
    const displayName = [S.names.get(ref), result.condition_name, result.die_id && "Die " + result.die_id].filter(Boolean).join(" · ");
    const options = { displayName, resultVersion:S.version };
    const edit = S.ctx.ui.button("학습 데이터 생성", () => openGrainEditor(S.ctx.api, im, null, options));
    S.viewHost.append(h("h3", { class: "res-view-title", text: displayName }), metrics, figure.el, reviewControls(S.ctx, im, result), edit);
    if (result.bond) S.viewHost.appendChild(voidTable(result.bond));
    else if (result.bond_note) S.viewHost.appendChild(h("p", { class: "ui-muted", text: result.bond_note }));
}

// void 목록(이미지 하나): 위치·폭·두께. 의심 void는 표시한다.
function voidTable(b) {
    const list = Array.isArray(b.voids) ? b.voids : [];
    const box = h("div", { class: "res-voids" });
    if (!list.length) {
        const found = Number.isFinite(b.void_count);
        box.appendChild(h("p", { class: "ui-muted res-voids-title", text: found ? "검출한 void와 pore가 없습니다." : "void 미산출 · 접합 부위를 판독하지 못했습니다." }));
        return box;
    }
    // 계면 void: 접합선에 닿은 것(IVL에 든다). 주변 pore: 접합선에서 떨어진 것(IVL에 들지 않는다).
    const nSus = list.filter((v) => v.grade === "suspected").length;
    const nIf = list.filter((v) => v.grade !== "suspected" && v.interface !== false).length;
    const nPore = list.length - nSus - nIf;
    box.appendChild(h("p", { class: "res-voids-title", text: "계면 void " + nIf + "개 · 주변 pore " + nPore + "개" + (nSus ? " · 의심 " + nSus + "개" : "") + " (왼쪽부터)" }));
    const head = h("tr", {}, th("#", true), th("위치 (nm)", true), th("폭 (nm)", true), th("두께 (nm)", true), th("종류"));
    const body = h("tbody");
    list.forEach((v, i) => {
        const sus = v.grade === "suspected";
        const kind = v.interface === false ? "주변 pore" : "계면 void";
        body.appendChild(h("tr", { class: sus && "is-sus" }, td(String(i + 1), true), td(val(v.x_center_nm), true), td(val(v.width_nm), true), td(val(v.thickness_nm), true),
            h("td", { class: "res-void-grade", text: sus ? "의심 · " + kind : kind })));
    });
    box.appendChild(h("div", { class: "ui-table-wrap res-voids-wrap" }, h("table", { class: "ui-table ui-table--compact res-table" }, h("thead", {}, head), body)));
    return box;
}
