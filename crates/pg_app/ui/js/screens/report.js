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
    S = { ctx, root: container, titlePending: null, saving: false };
    build();
    paint(ctx.store.get() || {});
    ctx.subscribe((v) => paint(v || {}));
}

export function unmount() {
    S = null;
}

function build() {
    const { ui } = S.ctx;
    const v = S.ctx.store.get() || {};
    S.title = ui.textField({
        label: "보고서 제목", value: v.report_title || "", maxLength: 200, width: "long",
        hint: "비우면 조건 이름으로 저절로 만듭니다.",
        onChange: (t) => { S.titlePending = saveTitle(t); }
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
    // 제목 칸에 쓰는 중이 아니면 서버 값으로 맞춘다.
    if (document.activeElement !== S.title.input && typeof v.report_title === "string" && S.title.get() !== v.report_title && !S.titlePending) {
        S.title.set(v.report_title);
    }
}

async function saveTitle(t) {
    try {
        const r = await S.ctx.api.post("/api/report/title", { title: t.trim() });
        if (S && r && r.view) S.ctx.store.set(r.view);
    } catch (err) {
        if (S) S.ctx.ui.toast.error(err);
    } finally {
        if (S) S.titlePending = null;
    }
}

async function save(kind) {
    if (!S || S.saving) return;
    const { api, ui } = S.ctx;
    S.saving = true;
    S.htmlBtn.disabled = true;
    S.xlsxBtn.disabled = true;
    const btn = kind === "html" ? S.htmlBtn : S.xlsxBtn;
    let ok = false;
    ui.buttonState(btn, "busy", "만드는 중");
    S.status.textContent = kind === "html" ? "HTML 보고서를 만드는 중입니다…" : "Excel 파일을 만드는 중입니다…";
    try {
        // 제목을 고치고 바로 눌렀으면 제목을 먼저 보낸다.
        if (S.titlePending) await S.titlePending;
        const v = S.ctx.store.get() || {};
        if (S.title.get().trim() !== (v.report_title || "") && S.title.get().trim()) await saveTitle(S.title.get());
        const tz = -new Date().getTimezoneOffset();
        const res = await api.raw("/api/report." + kind + "?tz=" + tz, { method: "GET" });
        const blob = await res.blob();
        const name = fileName(res, kind);
        saveBlob(blob, name);
        ok = true;
        if (S) S.status.textContent = "저장했습니다: " + name + " (브라우저의 내려받기 폴더)";
    } catch (err) {
        if (S) {
            S.status.textContent = "";
            ui.toast.error(errorText(err));
        }
    } finally {
        if (S) {
            S.saving = false;
            ui.buttonState(btn, ok ? "done" : null, "저장됨");
            paint(S.ctx.store.get() || {});
        }
    }
}

function fileName(res, kind) {
    const raw = res.headers.get("X-File-Name");
    if (raw) {
        try { return decodeURIComponent(raw); } catch (e) { return raw; }
    }
    const t = (S.title.get().trim() || "보고서").replace(/[\\/:*?"<>|]+/g, "_");
    return t + "." + kind;
}
