// 4 보고서: 제목을 정하고 HTML·Excel로 저장한다.
// 서버 단계 results(분석이 끝난 뒤). 꼴은 crates/pg_app/API.md 3·6절.

import { h, clear } from "../lib/dom.js";
import { saveBlob, errorText } from "../lib/api.js";
import { boundaryDescription } from "./shared/edge-sensitivity.js";
import { downloadReview } from "./results/review.js";

export const title = "4 보고서";
export const help = [
    {
        title: "4 보고서",
        items: [
            "제목을 확인합니다. 비우면 조건 이름으로 저절로 만듭니다.",
            "[HTML 저장]: 그림과 표가 든 한 파일입니다. 브라우저로 엽니다.",
            "[Excel 저장]: 조건별·이미지별 값이 든 표입니다.",
            "프로그램을 끝내면 결과가 사라지니 먼저 저장하세요."
        ]
    }
];

let S = null;

export async function mount(container, ctx) {
    S = { ctx, root: container, titlePending: null, dirty: false, saving: false,
        version: ctx.store.get()?.result_version, stale:false, review:null, loading:false };
    build();
    paint(ctx.store.get() || {});
    ctx.subscribe((v) => paint(v || {}));
}

export async function canLeave() {
    const state = S;
    if (!state || state.stale) return true;
    if (state.saving) {
        state.ctx.ui.toast.info("보고서 파일을 준비하고 있습니다. 다운로드 후 이동하세요.");
        return false;
    }
    if (!state.dirty && !state.titlePending) return true;
    if (await syncTitle(state) !== null || state.stale) return true;
    return state.ctx.ui.dialog.confirm({title:"저장되지 않은 제목이 있습니다",
        message:"이동하면 지금 입력한 제목이 사라집니다.",okText:"제목을 버리고 이동"});
}

export function unmount() {
    S = null;
}

function build() {
    const state = S;
    const { ui } = state.ctx;
    const v = state.ctx.store.get() || {};
    S.title = ui.textField({
        label: "보고서 제목", value: v.report_title || "", maxLength: 200, width: "long",
        hint: "비우면 조건 이름으로 저절로 만듭니다.",
        onInput() {
            state.dirty = true;
            status(state, "");
        },
        onChange() {
            if (S === state && !state.saving) syncTitle(state);
        }
    });
    S.htmlBtn = ui.button("HTML 저장", () => save("html"), { kind: "primary", size: "big", icon: "download" });
    S.xlsxBtn = ui.button("Excel 저장", () => save("xlsx"), { size: "big", icon: "download" });
    S.wait = h("div");
    S.overview=h("div",{class:"rep-review"});
    S.status = h("p", { class: "rep-status", role: "status", "aria-live": "polite" });
    S.root.append(
        ui.screenHeader({ title: "4 보고서", lead: "제목을 확인하고 저장할 형식을 누르세요." }),
        S.wait, S.overview,
        ui.section({},
            S.title.el,
            h("div", { class: "rep-actions" }, S.htmlBtn, S.xlsxBtn),
            h("ul", { class: "rep-kinds" },
                h("li", { text: "HTML: 그림과 표가 든 한 파일(브라우저로 엶)" }),
                h("li", { text: "Excel: 조건별·이미지별 값 표" })),
            S.status)
    );
}

function changed(state) {
    state.stale=true;
    state.htmlBtn.disabled=state.xlsxBtn.disabled=state.title.input.disabled=true;
    const {ctx}=state;
    state.wait.replaceChildren(ctx.ui.notice({tone:"warn",title:"분석 결과가 바뀌었습니다",
        body:"이 화면에서 확인한 결과와 현재 분석이 다릅니다. 새 결과를 확인한 후 저장하세요.",
        actions:[ctx.ui.button("변경된 결과 확인",async()=>{
            await ctx.store.refresh();
            await ctx.go(ctx.store.nav().stage);
        })]}));
}

async function review(state,v){
    state.loading=true;
    try{
        const headers={"X-Result-Version":String(state.version)};
        const [r,manual]=await Promise.all(["/api/results","/api/intercept-review"].map(path=>state.ctx.api.get(path,{headers})));
        if(S!==state||state.stale)return;
        if(!r.ready){changed(state);return;}
        const images=r.images||[],ok=images.filter(a=>a.state?.state==="done").length;
        const excluded=images.filter(a=>!a.included).length;
        const failed=images.length-ok-excluded;
        const pending=images.filter(a=>a.included&&(a.line?.pending||a.unchecked?.length||a.scale_note)).length;
        const config=r.edge_sensitivity;
        const fib=images.filter(im=>im.included && im.case==="case2" && im.correction);
        const angles=[...new Set(fib.map(im=>im.correction.view_angle_deg))].sort((a,b)=>a-b);
        const nm = metric => metric?.value==null ? "미산출" : metric.text+" nm";
        const models=Object.keys(config.methods||{}).map(k=>k.toUpperCase().replace("CASE","CASE ")+" · "+boundaryDescription(config,k));
        const summary=(r.conditions||[]).map(c=>{
            const parts=c.parts||[];
            const allReference=parts.length && parts.every(p=>p.is_reference);
            return h("div",{class:"rep-condition"},
                h("strong",{text:[c.name,c.case_label,c.analysis_label,allReference&&"기준 조건"].filter(Boolean).join(" · ")}),
                h("div",{},parts.length ? parts.map(p=>h("div",{
                    text:p.label+" "+nm(p.intercept)+(p.is_reference&&!allReference?" (기준 조건)":"")+
                        " · 평균 ECD "+nm(p.ecd)+" · 면적 가중 ECD "+nm(p.area_weighted_ecd)
                })) : "미산출"));
        });
        state.review={ok};
        state.overview.replaceChildren(state.ctx.ui.section({title:"저장할 결과 · 기록 "+state.version,
            lead:models.join(" / ")},h("p",{text:"측정 완료 "+ok+"장 · 미산출 "+failed+"장 · 제외 "+excluded+"장"}),
            r.changes ? h("p",{class:"rep-caution review-memo", text:r.changes}) : null,
            pending?h("p",{class:"rep-caution",text:"장비 보정 또는 영역·접합선 미확인 "+pending+"장 · 보고서에 검토 상태가 함께 기록됩니다."}):null,
            failed?h("p",{class:"rep-caution",text:ok?"미산출 "+failed+"장은 비교값에서 빠집니다.":"측정에 성공한 사진이 없습니다. 결과에서 실패 원인을 확인하세요."}):null,
            fib.length?h("p",{text:"FIB 관찰각 "+angles.map(a=>a+"°").join(", ")+" · "+fib.length+"장 · 사진별 세로 보정 배율은 이미지별 표에 기록됩니다."}):null,
            summary.length?h("h3",{text:"평균 절편 길이와 ECD"}):null,summary,
            manual.rows?.length?h("p",{class:"review-memo",text:"동일 시험선 수동 대조 "+manual.rows.length+"건 포함"}):null,
            manual.inactive?.length?h("p",{class:"rep-caution",text:"이전 설정의 대조 "+manual.inactive.length+"건은 보고서에 포함하지 않습니다."}):null,
            manual.rows?.length || manual.inactive?.length ? state.ctx.ui.button("대조 기록 JSON 저장",()=>downloadReview(state.version, manual)) : null,
            state.ctx.ui.button("결과 다시 보기",()=>state.ctx.go("results"),{kind:"ghost"})));
        paint(v);
    }catch(err){
        if(S!==state)return;
        if(err.status===409)changed(state);
        else state.wait.replaceChildren(state.ctx.ui.notice({tone:"error",title:"저장할 결과를 확인하지 못했습니다",body:errorText(err),
            actions:[state.ctx.ui.button("다시 확인",()=>paint(state.ctx.store.get()))]}));
    }finally{state.loading=false;}
}

function paint(v) {
    if (!S) return;
    const { ui } = S.ctx;
    if(S.stale||S.version!==v.result_version||v.stage!=="results"){changed(S);return;}
    const ready = v.results_ready === true && !!S.review?.ok;
    S.htmlBtn.disabled = !ready || S.saving;
    S.xlsxBtn.disabled = !ready || S.saving;
    clear(S.wait);
    if(v.results_ready && !S.review && !S.loading) review(S,v);
    if (!v.results_ready) {
        S.wait.appendChild(ui.notice({ tone: "info", title: "분석이 끝나면 저장할 수 있습니다", body: "3 결과에서 진행을 볼 수 있습니다." }));
    }
    // 저장되지 않은 입력은 서버의 이전 제목으로 덮지 않는다.
    if (!S.dirty && !S.titlePending && !S.saving && document.activeElement !== S.title.input &&
        typeof v.report_title === "string" && S.title.get() !== v.report_title) {
        S.title.set(v.report_title);
    }
}

function status(state, message, error = false) {
    state.status.classList.toggle("is-error", error);
    state.status.textContent = message;
}

// 입력란을 떠나는 순간과 저장 단추를 누르는 순간에 같은 요청이 생길 수 있다.
// 같은 제목은 한 번만 전송하고, 연속 편집은 이전 쓰기가 끝난 뒤 순서대로 보낸다.
function syncTitle(state) {
    if(state.stale||!state.review?.ok)return Promise.resolve(null);
    const title = state.title.get().trim();
    const previous = state.titlePending;
    if (previous?.title === title) return previous.done;
    if (!previous && !state.dirty && title === state.ctx.store.get()?.report_title) {
        return Promise.resolve(title);
    }
    const request = { title };
    state.titlePending = request;
    request.done = (async () => {
        try {
            await previous?.done;
            if (S !== state || state.titlePending !== request) return null;
            const result = await state.ctx.api.post("/api/report/title", { title, version:String(state.version) });
            if (S !== state || state.titlePending !== request || state.title.get().trim() !== title) return null;
            // 빈 제목은 서버가 조건 이름으로 채운다. 확인하지 못한 제목으로는 저장하지 않는다.
            if (result?.view && result.view.result_version!==state.version){changed(state);return null;}
            const confirmed = result?.view?.report_title;
            if (!confirmed || (title && confirmed !== title)) throw "저장한 제목을 확인하지 못했습니다.";
            state.dirty = false;
            state.ctx.store.set(result.view);
            if (document.activeElement !== state.title.input) state.title.set(confirmed);
            return confirmed;
        } catch (err) {
            if (S === state && state.titlePending === request && state.title.get().trim() === title) {
                if(err.status===409)changed(state);
                state.dirty = true;
                status(state, "제목을 저장하지 못했습니다. " + errorText(err) + " 제목을 확인하고 다시 저장하세요.", true);
            }
            return null;
        } finally {
            if (state.titlePending === request) state.titlePending = null;
        }
    })();
    return request.done;
}

async function save(kind) {
    const state = S;
    if (!state || state.saving || state.stale || !state.review?.ok) return;
    const { api, ui } = state.ctx;
    state.saving = true;
    state.title.input.readOnly = true;
    state.htmlBtn.disabled = true;
    state.xlsxBtn.disabled = true;
    const btn = kind === "html" ? state.htmlBtn : state.xlsxBtn;
    let ok = false;
    ui.buttonState(btn, "busy", "만드는 중");
    status(state, kind === "html" ? "HTML 보고서를 만드는 중입니다…" : "Excel 파일을 만드는 중입니다…");
    try {
        const title = await syncTitle(state);
        if (!title || S !== state) return;
        const tz = -new Date().getTimezoneOffset();
        const res = await api.raw("/api/report." + kind + "?tz=" + tz, {
            method: "GET", headers: { "X-Report-Title": encodeURIComponent(title), "X-Result-Version": String(state.version) }
        });
        const blob = await res.blob();
        if (S !== state) return;
        const name = fileName(res, kind, title);
        saveBlob(blob, name);
        ok = true;
        status(state, "브라우저에 내려받기를 요청했습니다. " + name);
    } catch (err) {
        if (S === state) {
            if (err.status === 409) changed(state);
            status(state, "파일을 저장하지 못했습니다. " + errorText(err), true);
        }
    } finally {
        if (S === state) {
            state.saving = false;
            state.title.input.readOnly = false;
            ui.buttonState(btn, ok ? "done" : null, "내려받기 요청됨");
            paint(state.ctx.store.get() || {});
        }
    }
}

function fileName(res, kind, title) {
    const raw = res.headers.get("X-File-Name");
    if (raw) {
        try { return decodeURIComponent(raw); } catch (e) { return raw; }
    }
    const t = (title || "보고서").replace(/[\\/:*?"<>|]+/g, "_");
    return t + "." + kind;
}
