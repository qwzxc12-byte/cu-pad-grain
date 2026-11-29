// ROI 설정 찾기: 손으로 맞춘 ROI를 정답으로 두고, 자동 ROI가 가장 많이 겹치는 설정을 찾는다.
// 서버 주소는 crates/pg_app/API.md 5절(/api/roi/tune).

import { h, clear } from "../../lib/dom.js";
import { errorText } from "../../lib/api.js";
import { progressBar } from "../../lib/progress.js";

const POLL_MS = 400;

function pct(v) {
    return (v * 100).toFixed(1) + "%";
}

// 켜고 끄는 값은 글로 보인다.
function valueText(key, v) {
    if (key === "bridge_dark" || key === "fit_straight") return v ? "켬" : "끔";
    return String(v);
}

/**
 * 대화 상자를 열고 바로 찾기 시작한다.
 * @param {object} ctx 화면 ctx(api, ui)
 * @returns {Promise<object|null>} 적용했으면 서버 응답({changed, kept, view, ...}), 아니면 null
 */
export async function openRoiTune(ctx) {
    const { api, ui } = ctx;
    const bar = progressBar({ label: "설정 찾기", text: "시작하는 중입니다" });
    const body = h("div", { class: "roi-tune" },
        h("p", { text: "손으로 맞춘 ROI와 가장 많이 겹치는 설정을 찾습니다." }), bar.el);
    let alive = true;
    let running = true;
    let applied = null;

    async function poll(dlg, st) {
        while (alive) {
            if (st.state !== "running") break;
            if (st.total) {
                bar.setMax(st.total);
                bar.set(st.done, st.done + " / " + st.total);
            }
            await new Promise((r) => setTimeout(r, POLL_MS));
            if (!alive) return;
            st = await api.get("/api/roi/tune");
        }
        running = false;
        if (alive) show(dlg, st);
    }

    function show(dlg, st) {
        clear(body);
        if (st.state !== "done") {
            body.appendChild(h("p", { text: st.message || "찾기를 그만두었습니다." }));
            return;
        }
        const n = st.images.length;
        const row = (name, a, b) => h("tr", null, h("th", { scope: "row", text: name }),
            h("td", { class: "is-num", text: a }), h("td", { class: "is-num", text: b }));
        const table = (first, rows) => h("div", { class: "ui-table-wrap" }, h("table", { class: "ui-table ui-table--compact" },
            h("thead", null, h("tr", null, h("th", { scope: "col", text: first }),
                h("th", { scope: "col", class: "is-num", text: "지금" }), h("th", { scope: "col", class: "is-num", text: "찾은 설정" }))),
            h("tbody", null, rows)));
        const low = (key) => Math.min(...st.images.map((x) => x[key]));
        body.appendChild(table("손으로 맞춘 ROI와 겹침(" + n + "장)", [
            row("평균", pct(st.mean_before), pct(st.mean_after)),
            n > 1 ? row("가장 낮은 이미지", pct(low("before")), pct(low("after"))) : null
        ]));
        if (!st.steps.length) {
            body.appendChild(h("p", { text: "지금 설정보다 나은 값을 찾지 못했습니다. 남은 차이는 손으로 고쳐 주세요." }));
            return;
        }
        body.appendChild(table("바뀌는 값", st.steps.map((x) => row(x.name, valueText(x.key, x.from), valueText(x.key, x.to)))));
        const notes = [];
        if (n < 3) notes.push("맞춘 이미지가 " + n + "장뿐이라 다른 이미지에도 맞는지 알 수 없습니다. 3장 이상 맞춘 뒤 다시 찾아 보세요.");
        else if (st.held_out <= st.mean_before) notes.push("다른 이미지에는 안 맞을 수 있습니다(한 장씩 빼고 본 겹침 " + pct(st.held_out) + ").");
        if (st.mixed_scale) notes.push("배율이 다른 이미지가 섞여 있습니다. 화소 단위 값은 배율마다 다르게 작용합니다.");
        if (st.left_out) notes.push("맞춘 이미지가 많아 앞의 " + n + "장만 썼습니다.");
        for (const t of notes) body.appendChild(h("p", { class: "roi-tune-note", text: t }));
        body.appendChild(h("p", { text: "[적용]을 누르면 설정 파일로 저장하고, 손대지 않은 이미지의 ROI를 다시 찾습니다. 손으로 맞춘 ROI는 그대로입니다." }));
        const ok = dlg.querySelector("[data-primary='1']");
        ok.disabled = false;
        ok.focus();
    }

    let busy = false;
    await ui.dialog.open({
        title: "ROI 설정 찾기",
        body,
        actions: [{ label: "닫기", value: "close", kind: "quiet" }, { label: "적용", value: "apply", kind: "primary", disabled: true }],
        beforeClose: async (v) => {
            if (busy) return false;
            if (v !== "apply") return true;
            busy = true;
            const ok = document.querySelector("dialog[open] [data-primary='1']");
            ok.disabled = true;
            ok.textContent = "적용하는 중…";
            try {
                applied = await api.post("/api/roi/tune/apply", {});
                return true;
            } catch (e) {
                return errorText(e);
            } finally {
                busy = false;
                ok.disabled = false;
                ok.textContent = "적용";
            }
        },
        guardCancel: true,
        onOpen: async ({ dialog, setError }) => {
            try {
                await poll(dialog, await api.post("/api/roi/tune", {}));
            } catch (e) {
                running = false;
                if (!alive) return;
                clear(body);
                setError(errorText(e));
            }
        }
    });
    alive = false;
    if (running) api.post("/api/roi/tune/cancel", {}).catch(() => {});
    return applied;
}
