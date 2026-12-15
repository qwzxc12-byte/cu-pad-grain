// 2 ROI 확인: 모든 이미지를 작은 그림으로 보이고(ROI·접합선·void 겹침), 틀린 것만 눌러 고친다.
// 서버 단계 roi. 꼴은 crates/pg_app/API.md 4.2절.
//
// - 확인이 필요한 이미지(needs_check)는 서버가 맨 앞에 둔다. 표시를 달아 먼저 보이게 한다.
// - 그림을 누르면 큰 보기(고치기)로 바뀐다. [완료]는 그 이미지의 표시를 모두 [맞음]으로 하고 목록으로 돌아온다.
// - 화면의 주 단추는 서버가 준 next.label([분석 시작] 또는 [결과 보기])이다.

import { h, s, clear } from "../lib/dom.js";
import { icon } from "../lib/icons.js";
import { errorText } from "../lib/api.js";
import { createImageCache, imageNames, loadImage } from "./shared/images.js";
import { openRoiTune } from "./shared/roi-tune.js";
import { angleSummary } from "./shared/fib-angle.js";
import { analysisPlan, boundaryIssue, saveBoundaryPlan } from "./shared/edge-sensitivity.js";

export const title = "2 ROI 확인";
export const help = [
    {
        title: "2 ROI 확인",
        items: [
            "작은 그림의 하늘색 선이 프로그램이 찾은 분석 영역(ROI)입니다. 분홍 선은 접합선, 주황·빨강은 void입니다.",
            "결정립 경계 분석 설정에서 CASE별 검출 방법, 명암 대비 보정, 민감도를 고른 뒤 [분석 시작]을 누릅니다.",
            "같은 시편과 부위에 조건이 둘 이상이면 비교 기준을 고릅니다. 차이는 비교할 조건에서 기준을 뺀 값입니다. 위·아래 pad와 접합면은 같은 기준을 씁니다.",
            "'확인 필요' 표시가 있는 그림을 눌러 맞는지 보고, 맞으면 [완료]를 누릅니다.",
            "접합선이 '후보(확인 안 함)'이면, 맞을 때 [이 후보 그대로 사용](또는 Enter)을 누릅니다. 선은 움직이지 않습니다. 틀리면 선을 끌어 옮깁니다.",
            "ROI가 틀리면 꼭짓점을 끌거나 [ROI 다시 그리기]로 새로 그립니다. 접합선은 선을 끌어 옮깁니다.",
            "Cu가 이어지는 곳을 ROI 변이 자르면 [Cu 내부를 자른 변]을 누르고 그 변을 누릅니다. 그 변에서 끝난 절편은 ½로 세고, 닿은 grain은 ECD에서 뺍니다.",
            "접합선을 못 찾은 이미지는 결정 size만 잽니다. 가운데 점선을 접합면으로 끌면 BIF·GPD·void도 잽니다.",
            "ROI가 여러 이미지에서 비슷하게 틀리면 3장 이상 손으로 맞춘 뒤 [ROI 설정 찾기]를 누릅니다. 나머지 이미지에 맞는 설정을 찾아 줍니다.",
            "분석에 쓰지 않을 이미지는 [이 이미지 빼기]를 누릅니다. 뺀 이미지는 눌러서 [다시 넣기]로 되살립니다.",
            "확인하지 않은 이미지도 자동 값으로 분석할 수 있습니다. 보고서에 '확인 안 함'으로 남습니다."
        ]
    }
];

const VOID_SHOWN = new Set(["auto", "needs_confirm"]);

let S = null;

export async function mount(container, ctx) {
    S = { ctx, root: container, editRef: null, viewer: null, gridSig: "", cache: createImageCache(ctx.api), editToken: 0, starting: false,
        writes: new Map(), pending: new Map(), saveErr: null, finishing: false };
    const v0 = ctx.store.get() || {};
    if (v0.stage === "results" && ctx.params && ctx.params.back) await moveBackToRoi();
    build();
    paint(ctx.store.get() || {});
    ctx.subscribe((v) => paint(v || {}));
}

export async function canLeave(){
    const state=S;
    if(!state)return true;
    if(state.starting)return state.ctx.store.get().stage === "results";
    if(state.editRef && !await editsSaved(state))return false;
    if(state.plan.changes(state.ctx.store.get().edge_sensitivity).length || referenceChanged(state))
        return state.ctx.ui.dialog.confirm({title:"적용 전 설정이 있습니다",message:"다른 단계로 이동하면 아직 적용하지 않은 분석 설정과 비교 기준이 사라집니다.",okText:"선택을 버리고 이동"});
    return true;
}

// 목록·단계 이동 모두 마지막 키보드 입력과 저장 응답을 기다린다.
async function editsSaved(state) {
    const ref = state.editRef;
    if (state.finishing || !ref) return false;
    if (state.viewer?.isDrawingPolygon()) {
        state.ctx.ui.toast.info("첫 점을 눌러 ROI를 닫거나 Esc로 그리기를 취소하세요.");
        state.viewer.focus();
        return false;
    }
    state.viewer?.flushEdits();
    while (isPending(ref)) {
        await state.writes.get(ref);
        if (S !== state || state.editRef !== ref) return false;
        state.viewer?.flushEdits();
    }
    if (state.saveErr?.ref === ref && !state.saveErr.changed) {
        state.ctx.ui.toast.info("저장하지 못했습니다. 다시 시도하거나 저장된 값으로 돌아가세요.");
        state.side?.querySelector(".ui-notice button")?.focus();
        return false;
    }
    return S === state && ref === state.editRef;
}

async function returnToList() {
    if (S && await editsSaved(S)) closeEdit();
}

export function unmount() {
    if (!S) return;
    // 그림 주소를 놓기 전에 화면에서 먼저 뗀다.
    S.undoToast?.close();
    S.root.remove();
    closeViewer();
    S.cache.release();
    S = null;
}

// ── 뼈대 ──
function build() {
    const { ui } = S.ctx;
    S.mainBtn = ui.button("분석 시작", () => startAnalysis(), { kind: "primary", size: "big", icon: "arrowRight" });
    S.referenceBox = h("div", {class:"roi-reference", hidden:true});
    S.referenceFields = [];
    S.referenceDrafts = new Map();
    S.plan = analysisPlan(S.ctx, () => updateStartButton(S.ctx.store.get()));
    S.gpuHint=h("p",{class:"roi-gpu-hint",role:"status",hidden:true});
    S.showMethods = ui.button("검출 방법 선택", () => {
        S.plan.el.querySelector("details").open = true;
        const box = S.plan.el.querySelector('[data-case="'+S.issueCase+'"]') || S.plan.el.querySelector("fieldset:not([hidden])");
        box?.querySelector("select")?.focus();
    });
    S.plan.el.append(S.referenceBox, h("div", {class:"roi-method-help"}, S.gpuHint,S.showMethods),
        h("div", { class: "roi-plan-actions" }, S.mainBtn));
    const diag=document.getElementById("ai-diagnostics");
    const update=()=>{if(S)updateStartButton(S.ctx.store.get());};
    diag?.addEventListener("gpu-change",update);
    S.ctx.onCleanup(()=>diag?.removeEventListener("gpu-change",update));
    S.head = ui.screenHeader({
        title: "2 ROI 확인",
        lead: "이미지를 눌러 분석 영역을 확인하고, CASE별로 결정립 경계를 찾을 방법을 선택하세요."
    });
    S.lockBox = h("div");
    S.summary = h("div", { class: "roi-summary" });
    S.grid = h("div", { class: "roi-grid" });
    S.gridBox = h("div", { class: "roi-gridbox" }, S.summary, S.grid);
    S.editBox = h("div", { class: "roi-edit", hidden: true });
    S.root.append(S.head, S.lockBox, S.plan.el, S.gridBox, S.editBox);
}

function referenceChanged(state) {
    return state.referenceFields.some(item => item.field.get() !== item.initial);
}

function paintReferences(groups) {
    const state = S;
    const key = JSON.stringify(groups);
    if (state.referenceKey === key) return;
    state.referenceKey = key;
    state.referenceBox.hidden = !groups.length;
    state.referenceBox.replaceChildren();
    state.referenceFields = groups.map(({id, label, choices, selected}) => {
        const initial = selected || choices[0];
        const chosen = state.referenceDrafts.get(id) || initial;
        const options = choices.map(name => ({value:name, label:name}));
        const missing = !choices.includes(chosen);
        if (missing) options.unshift({value:"", label:"이전 기준 없음 · 다시 선택"});
        const field = state.ctx.ui.select({
            label:label + " 기준 조건", options, value:missing ? "" : chosen,
            onChange(value) {
                state.referenceDrafts.set(id, value);
                field.setError("");
                updateStartButton(state.ctx.store.get());
            }
        });
        if (missing) field.setError("기준 조건 "+chosen+"이 대상에서 빠졌습니다. 다른 기준을 선택하세요.");
        state.referenceBox.append(field.el);
        return {id, initial, field};
    });
    if (groups.length) state.referenceBox.append(h("p",{class:"ui-muted",text:"차이 = 비교 조건 − 기준 조건. 처음에는 이름순 첫 조건을 선택합니다."}));
}

function updateStartButton(view) {
    const next = view.next || {};
    const config=view.edge_sensitivity;
    S.plan.describe(config);
    const edits = S.plan.changes(config);
    const changed = edits.length>0;
    let issue = "";
    S.issueCase = "";
    if (next.action!=="results" || changed) {
        for (const [key,method] of Object.entries(config?.methods||{})) {
            if (!Number.isFinite(config.cases?.[key])) continue;
            const draft = edits.find(e=>e.case===key) || {method, checkpoint:config.checkpoints?.[key]};
            issue = boundaryIssue(draft);
            if (issue) { S.issueCase = key; break; }
        }
    }
    S.gpuHint.hidden = !issue;
    S.gpuHint.textContent = issue;
    S.showMethods.hidden = !issue || document.getElementById("ai-diagnostics")?.dataset.gpu === "checking";
    S.showMethods.disabled = S.starting;
    S.mainBtn.disabled = S.starting || next.can === false || !!issue || S.referenceFields.some(x => !x.field.get());
    S.mainBtn.querySelector("span").textContent = changed ? "선택한 설정으로 분석 시작" :
        next.action === "results" && referenceChanged(S) ? "선택한 기준으로 결과 보기" : next.label || "분석 시작";
}

function images(v) {
    return Array.isArray(v.images) ? v.images : [];
}

function paint(v) {
    if (!S) return;
    const { ui } = S.ctx;
    const inRoi = v.stage === "roi";
    clear(S.lockBox);
    if (!inRoi) {
        S.lockBox.appendChild(ui.notice({
            tone: "info",
            title: "분석을 마쳤습니다",
            body: "ROI를 고치려면 [ROI 고치기]를 누르세요. 고친 뒤 [분석 시작]을 다시 누르면 됩니다.",
            actions: [ui.button("ROI 고치기", () => moveBackToRoi())]
        }));
    }
    S.plan.el.hidden = !inRoi || !!S.editRef;
    paintReferences(v.references || []);
    S.plan.update(v.edge_sensitivity);
    updateStartButton(v);
    paintSummary(v);
    // 분석 시작 직후에는 곧 폐기할 주소로 썸네일을 다시 읽지 않는다.
    if (!(S.starting && v.stage === "results")) paintGrid(v, inRoi);
    if (S.editRef) {
        paintEditSide(v);
        const im = images(v).find((x) => x.ref === S.editRef);
        if (im && S.voidKey !== undefined) refreshVoidLayer(im);
    }
}

function paintSummary(v) {
    clear(S.summary);
    const sm = v.summary || {};
    const parts = ["모두 " + (sm.total || 0) + "장"];
    if (sm.to_check) parts.push("확인 필요 " + sm.to_check + "장");
    if (sm.excluded) parts.push("뺀 이미지 " + sm.excluded + "장");
    const none = v.stage === "roi" && (sm.total || 0) > 0 && !sm.analyzable;
    const hint = none ? " · 분석할 이미지가 없습니다. 뺀 이미지를 눌러 사유를 보고, 쓸 이미지는 [다시 넣기]를 누르세요."
        : sm.to_check ? " · 확인 필요 그림을 눌러 보세요." : " · 남은 확인 항목이 없습니다.";
    S.summary.appendChild(h("p", { class: "roi-count" }, h("strong", { text: parts.join(" · ") }), h("span", { class: "roi-count-hint", text: hint })));
    if (v.review_count) S.summary.append(h("p", {class:"ui-muted", text:"보관 중인 수동 기록 "+v.review_count+"건 · ROI나 설정이 달라진 사진은 대조에서 빠지며 이전 기록은 결과 화면에서 JSON으로 저장할 수 있습니다."}));
    const p = v.progress || {};
    if (p.running) {
        S.summary.appendChild(h("p", { class: "roi-busy" }, h("span", { class: "ui-spinner", "aria-hidden": "true" }),
            h("span", { text: (p.message || "void를 찾는 중입니다") + (p.total ? " (" + p.done + "/" + p.total + ")" : "") })));
    }
    if (v.stage === "roi" && images(v).some((im) => !im.excluded && im.shape && im.shape.roi_edited)) {
        S.summary.appendChild(S.ctx.ui.button("ROI 설정 찾기", () => findRoiSettings(), { size: "small" }));
    }
    S.summary.appendChild(legendLine(images(v).some((im) => im.analysis === "joint")));
}

function legendLine(joint) {
    const item = (cls, text) => h("span", { class: "roi-legend-item" }, h("span", { class: ["roi-swatch", cls], "aria-hidden": "true" }), h("span", { text }));
    return h("p", { class: "roi-legend" }, item("is-roi", "ROI"), joint ? item("is-bond", "접합선") : null, joint ? item("is-void", "void") : null);
}

// ── 작은 그림 목록 ──
function paintGrid(v, interactive) {
    const list = images(v);
    const sig = JSON.stringify([interactive, list.map((im) => [im.ref, im.condition_name, im.die_id, im.px_w_nm, im.px_h_nm, im.correction, im.scale_manual, im.needs_check, im.excluded && im.excluded.reason, im.shape, (im.flags || []).map((f) => [f.code, f.resolved])])]);
    if (sig === S.gridSig) return;
    S.gridSig = sig;
    S.names = imageNames(list);
    clear(S.grid);
    if (!list.length) {
        S.grid.appendChild(h("p", { class: "ui-muted", text: "이미지가 없습니다. 1 입력에서 이미지를 넣어 주세요." }));
        return;
    }
    for (const im of list) S.grid.appendChild(card(im, interactive));
}

function card(im, interactive) {
    const W = im.width || 1;
    const H = im.height || 1;
    const fig = h("div", { class: "roi-thumb" });
    fig.style.aspectRatio = W + " / " + H;
    const base = h("img", { class: "roi-thumb-img", alt: "" });
    fig.appendChild(base);
    S.cache.get("t:" + im.ref, im.ref, "thumb").then((u) => { if (u && base.isConnected) base.src = u; });
    const sh = im.shape || {};
    if (sh.voids && VOID_SHOWN.has(sh.voids.state) && im.included !== false) {
        const vi = h("img", { class: "roi-thumb-voids", alt: "" });
        fig.appendChild(vi);
        S.cache.get("v:" + im.ref + ":" + sh.voids.revision, im.ref, "voids", 256).then((u) => { if (u && vi.isConnected) vi.src = u; });
    }
    fig.appendChild(overlaySvg(im, W, H));

    const status = h("p", { class: "roi-card-status" });
    if (im.excluded) {
        status.append(icon("ban"), h("span", { text: im.excluded.reason || "뺀 이미지" }));
    } else if (im.needs_check) {
        const open = (im.flags || []).filter((f) => !f.resolved).map((f) => f.label);
        status.append(icon("warn"), h("span", { text: open.length ? open.join(", ") : "확인 필요" }));
    } else if (sh.roi_edited || (sh.bond && sh.bond.source === "manual")) {
        const parts = [sh.roi_edited && "ROI 고침", sh.bond && sh.bond.source && sh.bond.source !== "auto" && "접합선 " + sh.bond.label].filter(Boolean);
        status.append(icon("edit"), h("span", { text: parts.join(" · ") }));
    } else if (sh.bond && sh.bond.source === "confirmed") {
        status.append(icon("check"), h("span", { text: "접합선 " + sh.bond.label }));
    } else if (noBond(im)) {
        status.append(icon("info"), h("span", { text: "접합선 없음 — 결정 size만" }));
    } else {
        status.append(icon("check"), h("span", { text: "자동" }));
    }
    const caption = h("div", { class: "roi-card-cap" },
        h("p", { class: "roi-card-name", text: S.names.get(im.ref), title: im.path||im.file_name }),
        h("p", { class: "roi-card-cond", text: im.condition_name + (im.die_id ? " · Die "+im.die_id : "") }),
        im.px_w_nm&&im.px_h_nm ? h("p",{class:"roi-scale",text:Number(im.px_w_nm.toPrecision(5))+" × "+Number(im.px_h_nm.toPrecision(5))+" nm/px"+(im.scale_manual?" · 수동 입력":"")}) : null,
        angleSummary(im) ? h("p",{class:"roi-scale",text:angleSummary(im)}) : null,
        status);
    const cls = ["roi-card", im.needs_check && !im.excluded && "is-check", im.excluded && "is-excluded"];
    if (!interactive) return h("div", { class: cls }, fig, caption);
    const b = h("button", { type: "button", class: cls, dataset:{ref:im.ref}, title: "눌러서 크게 보고 고치기" }, fig, caption);
    b.addEventListener("click", () => openEdit(im.ref));
    return b;
}

/** 분석 2인데 접합선이 없는지(그 이미지는 결정 size만 잰다). */
function noBond(im) {
    return im.analysis === "joint" && !(im.shape || {}).bond;
}

function overlaySvg(im, W, H) {
    const svg = s("svg", { class: "roi-thumb-svg", viewBox: "0 0 " + W + " " + H, preserveAspectRatio: "none", "aria-hidden": "true" });
    const sh = im.shape || {};
    if (Array.isArray(sh.roi) && sh.roi.length >= 3) {
        svg.appendChild(s("polygon", { class: "roi-poly", points: sh.roi.map((p) => p[0] + "," + p[1]).join(" ") }));
        for (const i of Array.isArray(sh.cut_edges) ? sh.cut_edges : []) {
            const a = sh.roi[i];
            const b = sh.roi[(i + 1) % sh.roi.length];
            if (a && b) svg.appendChild(s("line", { class: "roi-cut", x1: a[0], y1: a[1], x2: b[0], y2: b[1] }));
        }
    }
    if (sh.bond && Number.isFinite(sh.bond.y0)) {
        const sl = Number(sh.bond.slope) || 0;
        svg.appendChild(s("line", { class: ["roi-bond", sh.bond.source === "candidate" && "is-candidate"].filter(Boolean).join(" "), x1: 0, y1: sh.bond.y0, x2: W, y2: sh.bond.y0 + sl * W }));
    }
    return svg;
}

// ── 큰 보기(고치기) ──
function findImage(ref) {
    const v = S.ctx.store.get() || {};
    return images(v).find((im) => im.ref === ref) || null;
}

async function openEdit(ref) {
    const im = findImage(ref);
    if (!im) return;
    const { ui, api } = S.ctx;
    closeViewer();
    S.cutPick = false;
    S.saveErr = null;
    S.voidKey = undefined; // 바탕 영상을 받은 뒤에 "" 로 바꾼다(그 전에는 void 겹침을 넣지 않는다)
    S.editRef = ref;
    S.editKey = S.ctx.store.get().roi_key;
    const my = ++S.editToken;
    S.gridBox.hidden = true;
    S.plan.el.hidden = true;
    S.editBox.hidden = false;
    clear(S.editBox);

    const host = h("div", { class: "roi-edit-view" });
    S.side = h("div", { class: "roi-edit-side" });
    S.sideSig = "";
    S.backBtn = ui.button("목록으로", returnToList, { kind: "quiet", icon: "chevronLeft" });
    S.editBox.append(h("div", { class: "roi-edit-top" },
        S.backBtn,
        h("p", { class: "roi-edit-title" }, h("strong", { text: S.names.get(ref) }), h("span", { class: "ui-muted", text: "  " + im.condition_name + (im.die_id ? " · Die " + im.die_id : "") }))),
        h("div", { class: "roi-edit-body" }, host, S.side));
    paintEditSide(S.ctx.store.get() || {});

    const viewer = ui.createViewer(host, {
        label: im.file_name + " 크게 보기", height: "fill", sourceWidth: im.width, sourceHeight: im.height,
        loadBlob: (u) => api.getBlob(u)
    });
    S.viewer = viewer;
    try {
        const b = await loadImage(api, ref, "base", 1600);
        if (!S || my !== S.editToken || viewer !== S.viewer) return;
        await viewer.setBase(b.blob, { ratio: b.ratio });
    } catch (err) {
        if (S && my === S.editToken) ui.toast.error(err);
        return;
    }
    if (!S || my !== S.editToken) return;
    const latest = findImage(ref);
    if (!latest) return;
    S.editKey = S.ctx.store.get().roi_key;
    applyShapes(latest, false);
    S.voidKey = "";
    await refreshVoidLayer(latest);
    if (S && S.viewer === viewer) viewer.focus();
}

/** void 겹침을 서버의 지금 상태에 맞춘다(접합선을 옮기면 서버가 void를 다시 찾는다). */
async function refreshVoidLayer(im) {
    if (!S || !S.viewer) return;
    const viewer = S.viewer;
    const vs = (im.shape || {}).voids;
    const key = vs && VOID_SHOWN.has(vs.state) && im.included !== false ? vs.revision : "";
    if (key === S.voidKey) return;
    S.voidKey = key;
    viewer.removeLayer("voids");
    if (!key) return;
    try {
        const vb = await loadImage(S.ctx.api, im.ref, "voids", 1600);
        if (S && S.viewer === viewer && S.voidKey === key) await viewer.addLayer("voids", { src: vb.blob, label: "void", kind: "other", halo: false });
    } catch (e) {
        if (S?.viewer === viewer && S.voidKey === key) {
            S.voidKey = "";
            S.ctx.ui.toast.warn("void 표시를 읽지 못했습니다. 목록에서 사진을 다시 여세요.");
        }
    }
}

/** 서버 값으로 ROI·접합선을 보기에 넣는다. keep = 되돌리기 기록을 남길지(고친 뒤 서버 답을 다시 넣을 때). */
function applyShapes(im, keep) {
    if (!S.viewer) return;
    const sh = im.shape || {};
    const editable = im.included !== false;
    if (Array.isArray(sh.roi) && sh.roi.length >= 3) {
        S.viewer.setOutline({
            points: sh.roi.map((p) => ({ x: p[0], y: p[1] })), editable, keepHistory: keep,
            label: editable ? "ROI(꼭짓점 끌기, ＋로 넣기, 오른쪽 클릭으로 지우기)" : "ROI",
            cuts: Array.isArray(sh.cut_edges) ? sh.cut_edges : [],
            onCommit: (pts, cuts) => saveRoi(im.ref, pts, cuts),
            onCuts: editable ? (cuts) => saveCuts(im.ref, cuts) : undefined
        });
        S.viewer.setCutPick(S.cutPick);
    } else {
        S.viewer.setOutline(null);
    }
    if (im.analysis === "joint" && sh.bond) {
        S.viewer.setBond({
            y0: sh.bond.y0, slope: sh.bond.slope, state: sh.bond.source || sh.bond.state, editable, keepHistory: keep,
            onCommit: (b) => saveBond(im.ref, b),
            onAccept: editable && sh.bond.source === "candidate" ? () => acceptCandidate(im.ref, sh.bond.candidate) : undefined,
            onRevert: () => revertBond(im.ref)
        });
    } else if (im.analysis === "joint" && editable && (S.ctx.store.get() || {}).stage === "roi") {
        // 접합선을 못 찾았으면 가운데에 점선을 둔다. 끌어 놓으면 그 선이 접합선이 된다.
        S.viewer.setBond({
            y0: (im.height || 0) / 2, slope: 0, state: "guide", editable: true, keepHistory: keep,
            onCommit: (b) => saveBond(im.ref, b),
            onRevert: () => revertBond(im.ref)
        });
    } else {
        S.viewer.setBond(null);
    }
}

function paintEditSide(v) {
    if (!S || !S.side) return;
    const { ui } = S.ctx;
    const im = images(v).find((x) => x.ref === S.editRef);
    // 진행 중에는 1초마다 보기가 오므로, 바뀐 것이 있을 때만 다시 그린다(누르던 단추·그리기 안내가 사라지지 않게).
    const sh0 = (im && im.shape) || {};
    const sig = JSON.stringify([v.stage, !!im, im && im.excluded, im && im.flags, sh0.roi_edited, sh0.cut_edges, sh0.bond && [sh0.bond.source, sh0.bond.candidate], sh0.voids, !!(sh0.roi && sh0.roi.length),
        isPending(S.editRef), S.finishing, S.saveErr && S.saveErr.ref === S.editRef && [S.saveErr.changed, S.saveErr.message]]);
    if (sig === S.sideSig && S.side.firstChild) return;
    S.sideSig = sig;
    clear(S.side);
    if (!im) {
        S.side.appendChild(h("p", { text: "이 이미지를 찾지 못했습니다." }));
        S.side.appendChild(ui.button("목록으로", () => closeEdit(), { kind: "primary" }));
        return;
    }
    const sh = im.shape || {};
    const joint = im.analysis === "joint";
    const inRoi = v.stage === "roi";

    // 확인할 것(쉬운 말)
    const msgs = h("div", { class: "roi-edit-msgs" });
    const busy = isPending(S.editRef) || S.finishing;
    if (busy) msgs.appendChild(h("p", { class: "roi-busy", role: "status" }, h("span", { class: "ui-spinner", "aria-hidden": "true" }), h("span", { text: "검토 반영 중" })));
    const err = S.saveErr && S.saveErr.ref === S.editRef ? S.saveErr : null;
    S.backBtn.disabled = S.finishing;
    const locked = S.finishing || !!(err && !err.changed);
    if (S.viewer) S.viewer.el.inert = locked;
    if (err && err.changed) {
        msgs.appendChild(ui.notice({ tone: "warn", title: "접합선 후보가 바뀌어 다시 확인이 필요합니다", body: "지금 보이는 선이 새 후보입니다. 맞으면 [이 후보 그대로 사용]이나 [완료]를 누르세요." }));
    } else if (err && !busy) {
        const actions = err.conflict ? [] : [ui.button("다시 시도", () => retrySave(err))];
        actions.push(ui.button("수정 버리고 저장된 값 사용", () => discardSave(err)));
        msgs.appendChild(ui.notice({ tone: "error", title: "저장하지 못했습니다", body: err.message, actions }));
    }
    if (im.excluded) {
        msgs.appendChild(ui.notice({ tone: "info", title: "분석에서 뺀 이미지입니다", body: im.excluded.reason || "" }));
    } else {
        const open = (im.flags || []).filter((f) => !f.resolved);
        if (open.length) {
            msgs.appendChild(ui.notice({ tone: "warn", title: "확인해 주세요", body: open.map((f) => f.message || f.label) }));
        } else {
            if (!err && !busy) msgs.appendChild(ui.notice({ tone: "ok", title: "확인할 것이 없습니다", body: "맞으면 [완료]를 누르세요." }));
        }
        if (joint && sh.bond && sh.bond.label) msgs.appendChild(h("p", { class: "roi-edit-line", text: "접합선: " + sh.bond.label }));
        if (joint && sh.voids) {
            const vs = sh.voids;
            const t = vs.state === "computing" ? "void를 찾는 중입니다."
                : vs.state === "no_line" ? "접합선이 없어 void를 찾지 못했습니다."
                    : vs.state === "not_found" ? "void 미산출 · " + (vs.reason || "접합 부위를 확인할 수 없습니다.")
                        : "확정 void와 pore " + vs.count + "개" + (vs.suspected ? " · 의심 " + vs.suspected + "개" : "");
            msgs.appendChild(h("p", { class: "roi-edit-void", text: t }));
        }
    }
    S.side.appendChild(msgs);

    if (inRoi) {
        const tools = h("div", { class: "roi-edit-tools" });
        tools.inert = locked;
        if (!im.excluded) {
            const hasRoi = Array.isArray(sh.roi) && sh.roi.length >= 3;
            const howto = !joint ? "ROI 꼭짓점을 끌어 맞춥니다."
                : sh.bond ? "ROI 꼭짓점이나 접합선을 끌어 맞춥니다."
                    : "가운데 점선을 접합면으로 끌어 놓으면 접합선이 됩니다. 그대로 두면 결정 size만 잽니다.";
            tools.appendChild(h("p", { class: "roi-edit-howto", text: howto }));
            tools.appendChild(ui.button(hasRoi ? "ROI 다시 그리기" : "ROI 그리기", () => drawRoi(im.ref), { icon: "edit" }));
            if (hasRoi) {
                const n = Array.isArray(sh.cut_edges) ? sh.cut_edges.length : 0;
                const b = ui.button("Cu 내부를 자른 변" + (n ? " (" + n + ")" : ""), () => setCutPick(!S.cutPick), { icon: "edit" });
                b.setAttribute("aria-pressed", String(!!S.cutPick));
                S.cutBtn = b;
                S.cutHint = h("p", { class: "roi-draw-hint", role: "status", hidden: !S.cutPick, text: "Cu가 이어지는데 ROI가 자른 변을 누릅니다. 다시 누르면 풀립니다." });
                tools.append(b, S.cutHint);
            }
            if (sh.roi_edited) tools.appendChild(ui.button("자동 ROI로", async () => {
                if (sh.cut_edges?.length && !await ui.dialog.confirm({title: "자동 ROI로 돌아갈까요?", message: "직접 옮긴 꼭짓점과 Cu 내부를 자른 변 표시도 초기화됩니다.", okText: "초기화"})) return;
                await act("/api/roi/reset", { ref: im.ref }, true);
            }, { icon: "undo" }));
            if (joint && sh.bond && sh.bond.source === "manual") tools.appendChild(ui.button("자동 접합선으로", () => act("/api/bond", { ref: im.ref, reset: true }, true), { icon: "undo" }));
            tools.appendChild(ui.button("이 이미지 빼기", () => excludeImage(im), { kind: "quiet", icon: "ban" }));
        } else if (im.excluded.can_restore) {
            tools.appendChild(ui.button("다시 넣기", () => act("/api/restore", { ref: im.ref }, true), { icon: "undo" }));
        }
        S.side.appendChild(tools);
    }
    S.drawHint = h("p", { class: "roi-draw-hint", role: "status", hidden: true, text: "그림을 눌러 점을 찍습니다. 첫 점을 누르면 닫힙니다. Esc: 취소" });
    S.side.appendChild(S.drawHint);
    // [완료]가 함께 확인하는 항목을 미리 보인다.
    const ack = inRoi && !im.excluded ? (im.flags || []).filter((f) => f.can_accept && !f.resolved).map((f) => f.label) : [];
    const doneBtn = ui.button("완료", () => finishEdit(), { kind: "primary", size: "big", icon: "check", disabled: S.finishing || !!(err && !err.changed) });
    if (S.finishing) ui.buttonState(doneBtn, "busy", "검토 반영 중");
    S.side.appendChild(h("div", { class: "roi-edit-done" },
        ack.length ? h("p", { class: "roi-edit-ack", text: "[완료]를 누르면 함께 확인: " + ack.join(", ") }) : null,
        doneBtn));
}

/** 'Cu 내부를 자른 변' 고르기를 켜고 끈다. */
function setCutPick(on) {
    S.cutPick = !!on;
    if (S.viewer) S.viewer.setCutPick(S.cutPick);
    if (S.cutBtn) S.cutBtn.setAttribute("aria-pressed", String(S.cutPick));
    if (S.cutHint) S.cutHint.hidden = !S.cutPick;
}

function drawRoi(ref) {
    if (!S.viewer) return;
    setCutPick(false);
    S.drawHint.hidden = false;
    S.viewer.startPolygonDraw({
        onDone: (pts) => { if (S) { S.drawHint.hidden = true; saveRoi(ref, pts, []); } },
        onCancel: () => { if (S) S.drawHint.hidden = true; }
    });
}

async function saveRoi(ref, pts, cuts) {
    await act("/api/roi", { ref, points: pts.map((p) => [round2(p.x), round2(p.y)]), cut_edges: cuts || [] }, false);
}

async function saveCuts(ref, cuts) {
    await act("/api/roi/cuts", { ref, cut_edges: cuts }, false);
}

async function saveBond(ref, b) {
    await act("/api/bond", { ref, y0: b.y0, slope: b.slope }, false);
}

/** 옮기기를 되돌려 자동 접합선으로(옮기기 전의 확인은 그대로). */
async function revertBond(ref) {
    await act("/api/bond", { ref, reset: true, keep_review: true }, false);
}

/** 지금 후보를 그대로 쓰기로 확인한다(선은 옮기지 않는다). candidate = 보고 있던 후보의 지문. */
async function acceptCandidate(ref, candidate) {
    return !!(await act("/api/bond/accept", { ref, candidate }, false));
}

/** 이미지를 빼고, 잘못 눌렀을 때 바로 되돌릴 수 있게 알림에 [되돌리기]를 둔다. */
async function excludeImage(im) {
    const r = await act("/api/exclude", { ref: im.ref }, true);
    if (!r || !S) return;
    const ref = im.ref;
    S.undoToast?.close();
    S.undoToast=S.ctx.ui.toast.info(im.file_name + "을(를) 뺐습니다.", {
        ms: 8000,
        action: { label: "되돌리기", onClick: () => { if (S && (S.ctx.store.get() || {}).stage === "roi") act("/api/restore", { ref }, true); } }
    });
}

function isPending(ref) {
    return !!S && (S.pending.get(ref) || 0) > 0;
}

/**
 * 고친 것을 보낸다. 같은 이미지의 요청은 누른 차례대로 하나씩 보낸다(확인 → 완료가 뒤섞이지 않게).
 * reshape = 서버 답의 모양을 보기에 다시 넣을지(되돌리기·빼기 등). 실패하면 null이고 S.saveErr에 사유가 남는다.
 */
function act(path, body, reshape) {
    const st = S;
    const ref = body.ref;
    st.pending.set(ref, (st.pending.get(ref) || 0) + 1);
    if (st.saveErr?.ref === ref && st.saveErr.changed) st.saveErr = null;
    const run = (st.writes.get(ref) || Promise.resolve()).then(() => send(st, path, body, reshape));
    st.writes.set(ref, run);
    paintEditSide(st.ctx.store.get() || {});
    return run;
}

async function send(st, path, body, reshape) {
    const { api, store, ui } = st.ctx;
    const ref = body.ref;
    let r = null;
    let err = null;
    // 앞선 저장이 실패하면 뒤따른 조작도 같은 순서로 재시도할 수 있게 보관한다.
    const paused = st.saveErr?.ref === ref && !st.saveErr.changed;
    if (paused) {
        st.saveErr.following.push([path, body, reshape]);
    } else {
        try {
            const key = st.editRef === ref ? st.editKey : store.get()?.roi_key;
            r = await api.post(path, {...body, roi_key:key});
        } catch (e) {
            err = e;
        }
    }
    st.pending.set(ref, Math.max(0, (st.pending.get(ref) || 1) - 1));
    if (S !== st) {
        // 다른 화면으로 옮긴 뒤 답이 왔다: 상태는 맞춰 두고, 실패는 알린다.
        if (r && r.view) store.set(r.view);
        if (err) ui.toast.error(err);
        return r;
    }
    if (err) {
        st.saveErr = { ref, changed: err.code === "candidate_changed", conflict:err.status===409,
            message: errorText(err), retry: () => act(path, body, reshape), following:[] };
        if (st.saveErr.changed) {
            try {
                const fresh = await store.refresh();
                st.editKey = fresh.roi_key;
            } catch (e) {
                st.saveErr.changed = false;
                st.saveErr.message = errorText(e);
            }
        }
        if (S !== st) return null;
        if (st.editRef !== ref) ui.toast.error(err);
    } else if (r && r.view) {
        if (st.editRef === ref) st.editKey = r.view.roi_key;
        if(path==="/api/restore") st.undoToast?.close();
        store.set(r.view);
    }
    if (!isPending(ref) && !(st.saveErr?.ref===ref && !st.saveErr.changed)) refreshShapes(ref, !err && !reshape);
    paintEditSide(store.get() || {});
    return r;
}

async function retrySave(err) {
    if (S?.saveErr !== err || err.conflict) return;
    S.saveErr = null;
    const first = err.retry();
    await Promise.all([first, ...err.following.map(args => act(...args))]);
}

async function discardSave(err) {
    const st = S;
    if (st?.saveErr !== err || st.finishing) return;
    st.finishing = true;
    paintEditSide(st.ctx.store.get());
    try {
        const fresh = await st.ctx.store.refresh();
        if (S !== st || st.saveErr !== err) return;
        st.saveErr = null;
        st.editKey = fresh.roi_key;
        if (!findImage(err.ref) || fresh.stage !== "roi") closeEdit();
        else refreshShapes(err.ref, false);
    } catch (e) {
        err.message = "저장된 값을 읽지 못했습니다. "+errorText(e);
    } finally {
        st.finishing = false;
        if (S === st) paintEditSide(st.ctx.store.get());
    }
}

function refreshShapes(ref, keep) {
    if (!S || S.editRef !== ref) return;
    // 끌고 있거나 아직 보내지 않은 옮기기가 있으면 그것을 보낸 뒤의 답으로 맞춘다.
    if (S.viewer && S.viewer.isEditing()) return;
    const im = findImage(ref);
    if (im) applyShapes(im, keep);
}

/** [완료]: 먼저 보낸 것이 모두 저장된 뒤, 누를 때 보고 있던 표시만 [맞음]으로 하고 목록으로 돌아간다. */
async function finishEdit() {
    if (!S || S.finishing || (S.saveErr?.ref === S.editRef && !S.saveErr.changed)) return;
    if (S.viewer?.isDrawingPolygon()) {
        S.ctx.ui.toast.info("첫 점을 눌러 ROI를 닫거나 Esc로 그리기를 취소하세요.");
        S.viewer.focus();
        return;
    }
    const st = S;
    const ref = st.editRef;
    const before = findImage(ref);
    const seen = ((before && before.flags) || []).filter((f) => f.can_accept).map((f) => ({ flag: f.code, sig: f.sig }));
    const left = () => S !== st || st.editRef !== ref;
    st.saveErr = null; // 앞의 안내는 이미 보았다. 이번에 실패하면 다시 생긴다.
    st.finishing = true;
    paintEditSide(st.ctx.store.get() || {});
    try {
        if (st.viewer) st.viewer.flushEdits();
        await (st.writes.get(ref) || null);
        if (left() || (st.saveErr && st.saveErr.ref === ref)) return;
        const im = findImage(ref);
        if (im && !im.excluded && (st.ctx.store.get() || {}).stage === "roi") {
            if ((im.flags || []).some((f) => f.can_accept && !f.resolved && seen.some((x) => x.flag === f.code))) {
                const r = await act("/api/flag/accept-all", { ref, seen }, false);
                if (left()) return;
                if (!r) {
                    if (st.saveErr) st.saveErr.retry = () => finishEdit();
                    return;
                }
            }
            // 그사이 접합선 후보가 바뀌었으면 새 후보를 보이고 남는다.
            const now = findImage(ref) || {};
            const fresh = (now.flags || []).some((f) => f.code === "bond_check" && !f.resolved && !seen.some((x) => x.flag === f.code && x.sig === f.sig));
            if (fresh && (now.shape || {}).bond) {
                st.saveErr = { ref, changed: true, message: "" };
                refreshShapes(ref, false);
                return;
            }
        }
        closeEdit();
    } finally {
        if (S === st) {
            st.finishing = false;
            paintEditSide(st.ctx.store.get() || {});
        }
    }
}

function closeEdit() {
    if (!S) return;
    const ref = S.editRef;
    closeViewer();
    S.editRef = null;
    S.voidKey = undefined;
    S.side = null;
    S.editToken += 1;
    clear(S.editBox);
    S.editBox.hidden = true;
    S.gridBox.hidden = false;
    paint(S.ctx.store.get() || {});
    S.grid.querySelector(`button[data-ref="${CSS.escape(ref)}"]`)?.focus();
}

function closeViewer() {
    if (S && S.viewer) {
        S.viewer.el.remove();
        S.viewer.destroy();
        S.viewer = null;
    }
}

// ── [ROI 설정 찾기] ──
async function findRoiSettings() {
    const ctx = S.ctx;
    const r = await openRoiTune(ctx);
    if (!r) return;
    if (r.view) ctx.store.set(r.view);
    ctx.ui.toast.success("ROI 설정을 저장했습니다. ROI가 바뀐 이미지 " + r.changed + "장"
        + (r.kept ? " · 이전 설정은 " + r.kept + "에 남겼습니다." : "."));
}

// ── [분석 시작] ──
async function startAnalysis() {
    if (!S || S.starting) return;
    const state = S;
    const { ui, api, store } = state.ctx;
    const v = store.get() || {};
    const sm = v.summary || {};
    const n = v.next || {};
    if (n.can === false) {
        ui.toast.info((n.reasons || []).join(" ") || "아직 분석을 시작할 수 없습니다.");
        return;
    }
    if (!state.plan.validate(v.edge_sensitivity)) return;
    const references = state.referenceFields.map(({id, field}) => ({id, condition:field.get()}));
    const changes = state.plan.changes(v.edge_sensitivity);
    if ((n.action !== "results" || changes.length) && sm.to_check > 0) {
        const pick = await ui.dialog.open({
            title: "확인하지 않은 이미지가 있습니다",
            body: [h("p", { text: "확인하지 않은 이미지 " + sm.to_check + "장이 있습니다. 자동 값으로 분석할까요?" }),
                h("p", { class: "ui-muted", text: "보고서에는 '확인 안 함'으로 남습니다." })],
            actions: [{ label: "확인하기", value: "check", kind: "quiet" }, { label: "그대로 분석", value: "go", kind: "primary" }]
        });
        if (S !== state) return;
        if (pick === "check") {
            const first = images(store.get() || {}).find((im) => im.needs_check && !im.excluded);
            if (first) openEdit(first.ref);
            return;
        }
        if (pick !== "go") return;
    }
    updateStartButton(store.get());
    if (state.mainBtn.disabled) return;
    S.starting = true;
    state.referenceBox.inert = true;
    state.plan.setBusy(true);
    updateStartButton(v);
    S.ctx.setBusy("분석을 시작하는 중입니다…");
    let savingCase = null;
    let confirmed = v;
    try {
        for (const draft of changes) {
            savingCase = draft.case;
            // 가중치 파일은 복사한 뒤 Python으로 형식을 확인하므로 몇 초 걸린다.
            if (draft.checkpoint || draft.file) {
                state.ctx.setBusy(draft.file ? "가중치 파일을 읽고 확인하는 중입니다…" : "선택한 가중치 파일을 확인하는 중입니다…");
            }
            const saved = await saveBoundaryPlan(api, draft, confirmed);
            confirmed = saved.view;
            store.set(saved.view);
            if (S !== state) return;
        }
        savingCase = null;
        const r = await api.post("/api/stage", { to: "results", roi_key:confirmed.roi_key, references });
        if (r && r.view) store.set(r.view);
        if (S === state) await state.ctx.go("results");
    } catch (err) {
        if (S === state) {
            state.plan.setBusy(false);
            if (err.status === 409) {
                ui.toast.error(err);
                await store.refresh().catch(e => ui.toast.error(e));
            } else if (savingCase) state.plan.showError(savingCase, errorText(err));
            else ui.toast.error(err);
        }
    } finally {
        state.starting = false;
        state.referenceBox.inert = false;
        state.plan.setBusy(false);
        state.ctx.setBusy(null);
        if (S === state) updateStartButton(store.get());
    }
}

async function moveBackToRoi() {
    const ctx = S.ctx;
    ctx.setBusy("2 ROI 확인으로 돌아가는 중입니다…");
    try {
        const r = await ctx.api.post("/api/stage", { to: "roi" });
        if (r && r.view) ctx.store.set(r.view);
    } catch (err) {
        ctx.ui.toast.error(err);
    } finally {
        ctx.setBusy(null);
    }
}

function round2(x) {
    return Math.round(x * 100) / 100;
}
