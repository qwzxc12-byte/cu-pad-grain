// 4 보고서: 제목을 정하고 HTML·Excel로 저장한다.
// 서버 단계 results(분석이 끝난 뒤). 꼴은 crates/pg_app/API.md 3·6절.

import { h, clear } from "../lib/dom.js";
import { saveBlob, errorText } from "../lib/api.js";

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
    S = { ctx, root: container, titlePending: null, dirty: false, saving: false };
    build();
    paint(ctx.store.get() || {});
    ctx.subscribe((v) => paint(v || {}));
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
    S.status = h("p", { class: "rep-status", role: "status", "aria-live": "polite" });
    S.root.append(
        ui.screenHeader({ title: "4 보고서", lead: "제목을 확인하고 저장할 형식을 누르세요." }),
        S.wait,
        ui.section({},
            S.title.el,
            h("div", { class: "rep-actions" }, S.htmlBtn, S.xlsxBtn),
            h("ul", { class: "rep-kinds" },
                h("li", { text: "HTML: 그림과 표가 든 한 파일(브라우저로 엶)" }),
                h("li", { text: "Excel: 조건별·이미지별 값 표" })),
            S.status)
    );
}

function paint(v) {
    if (!S) return;
    const { ui } = S.ctx;
    const ready = v.results_ready === true;
    S.htmlBtn.disabled = !ready || S.saving;
    S.xlsxBtn.disabled = !ready || S.saving;
    clear(S.wait);
    if (!ready) {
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
            const result = await state.ctx.api.post("/api/report/title", { title });
            if (S !== state || state.titlePending !== request || state.title.get().trim() !== title) return null;
            // 빈 제목은 서버가 조건 이름으로 채운다. 확인하지 못한 제목으로는 저장하지 않는다.
            const confirmed = result?.view?.report_title;
            if (!confirmed || (title && confirmed !== title)) throw "저장한 제목을 확인하지 못했습니다.";
            state.dirty = false;
            state.ctx.store.set(result.view);
            if (document.activeElement !== state.title.input) state.title.set(confirmed);
            return confirmed;
        } catch (err) {
            if (S === state && state.titlePending === request && state.title.get().trim() === title) {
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
    if (!state || state.saving) return;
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
            method: "GET", headers: { "X-Report-Title": encodeURIComponent(title) }
        });
        const blob = await res.blob();
        if (S !== state) return;
        const name = fileName(res, kind, title);
        saveBlob(blob, name);
        ok = true;
        status(state, "브라우저에 내려받기를 요청했습니다. " + name);
    } catch (err) {
        if (S === state) {
            if (err.status === 409) state.dirty = true;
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
