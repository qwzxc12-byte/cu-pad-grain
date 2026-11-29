import { h } from "../../lib/dom.js";
import { errorText } from "../../lib/api.js";

export function sensitivityControls(ctx) {
    const { ui, store, api } = ctx;
    const group = h("div", { class: "ui-screen-actions", role: "group", "aria-label": "CASE별 Canny 민감도" });
    const buttons = new Map();
    for (const [key, name] of [["case1", "CASE 1"], ["case2", "CASE 2"]]) {
        const button = ui.button(name, () => edit(key, name));
        buttons.set(key, button);
        group.appendChild(button);
    }

    async function edit(key, name) {
        const view = store.get();
        const config = view.edge_sensitivity;
        const current = config?.cases[key];
        if (!Number.isFinite(current)) return;
        const results = view.stage === "results";
        const slider = ui.slider({
            label: "Canny 경계 민감도", min: 0, max: 100, step: 1, value: current,
            reference: { value: config.default, label: "기본" },
            hint: "높이면 흐린 경계를 더 찾지만 한 결정립이 여러 영역으로 나뉠 수 있습니다."
        });
        let saving = false;
        await ui.dialog.open({
            title: name + " 경계 민감도",
            body: [slider.el, h("p", { class: "ui-muted", text: results
                ? "이 CASE의 분석 대상 이미지를 모두 다시 계산합니다."
                : "이 CASE의 모든 조건에 적용합니다. [분석 시작]을 누르면 선택한 값으로 계산합니다." })],
            actions: [{ label: "취소", value: false, kind: "quiet" },
                { label: results ? "적용하고 다시 분석" : "적용", value: true, kind: "primary" }],
            guardCancel: true,
            async beforeClose(apply) {
                if (saving) return false;
                const value = slider.get();
                if (!apply || value === current) return true;
                saving = true;
                slider.setDisabled(true);
                try {
                    const r = await api.post("/api/settings/edge-sensitivity", { case: key, value });
                    store.set(r.view);
                    return true;
                } catch (err) {
                    return errorText(err);
                } finally {
                    saving = false;
                    slider.setDisabled(false);
                }
            }
        });
    }

    return {
        el: group,
        update(view) {
            for (const [key, button] of buttons) {
                const value = view.edge_sensitivity?.cases[key];
                button.hidden = !Number.isFinite(value);
                button.disabled = view.stage === "results" && !view.results_ready;
                if (!button.hidden) {
                    const name = key === "case1" ? "CASE 1" : "CASE 2";
                    button.querySelector("span").textContent = name + " · Canny 민감도 " + value;
                }
            }
        }
    };
}
