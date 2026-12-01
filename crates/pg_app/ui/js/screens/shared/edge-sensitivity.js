import { h, uid } from "../../lib/dom.js";
import { errorText } from "../../lib/api.js";

const cases = [["case1", "CASE 1"], ["case2", "CASE 2"]];

function selected(config, key) {
    return { case: key, method: config.methods[key], contrast: config.contrasts[key], value: config.cases[key] };
}

function settingsFields(ui, config, key, onEdit = () => {}) {
    const initial = selected(config, key);
    const hint = h("p", { id: uid("method-help"), class: "ui-field-hint", role: "status" });
    const method = ui.select({
        label: "경계 검출 방법", options: config.choices, value: initial.method,
        onChange(value) { describe(value); method.setError(""); onEdit(); }
    });
    method.select.setAttribute("aria-describedby", method.select.getAttribute("aria-describedby") + " " + hint.id);
    method.el.append(hint);
    const contrast = ui.select({
        label: "명암 대비 보정", options: config.contrast_choices, value: initial.contrast, onChange: onEdit,
        help: "작은 타일은 64화소 단위로 명암을 보정합니다. 약한 단차 강조는 ROI에서 반복되는 작은 밝기 차이를 더 벌립니다."
    });
    const slider = ui.slider({
        label: "경계 민감도", min: 0, max: 100, step: 1, value: initial.value,
        reference: { value: config.default, label: "기본" },
        hint: "높일수록 약한 경계도 후보에 포함합니다.", onInput: onEdit, onChange: onEdit
    });
    function describe(value) {
        hint.textContent = value === "ds_unet_initial"
            ? "학습 이력이 없는 모델로 실행합니다. 고정 시드로 초기화하며 결정립 경계 정확도는 검증되지 않았습니다. 로컬 PyTorch 환경이 필요합니다."
            : value === "ds_unet_adapted"
                ? "배포한 DS.pt와 best-head.pt로 실행합니다. 로컬 PyTorch 환경이 필요합니다."
                : "";
        hint.hidden = !hint.textContent;
    }
    describe(initial.method);
    return {
        el: h("div", { class: "edge-fields" }, method.el, contrast.el, slider.el),
        showError(message) { method.setError(message); method.select.focus(); },
        values: () => ({ case: key, method: method.get(), contrast: contrast.get(), value: slider.get() }),
        setDisabled(disabled) {
            method.select.disabled = contrast.select.disabled = disabled;
            slider.setDisabled(disabled);
        }
    };
}

/** Keep per-CASE drafts through ROI edits and progress updates until analysis starts. */
export function analysisPlan(ctx, onEdit) {
    const list = h("div", { class: "roi-plan-cases" });
    const rows = new Map();
    const el = ctx.ui.section({
        title: "결정립 경계 분석 설정",
        lead: "같은 CASE의 모든 조건에 적용합니다. 선택을 마친 뒤 분석을 시작하세요."
    }, list);
    function changes(config) {
        if (!config) return [];
        return [...rows.values()].map(row => row.fields.values()).filter(draft =>
            Number.isFinite(config.cases[draft.case]) &&
            (draft.method !== config.methods[draft.case] || draft.contrast !== config.contrasts[draft.case] || draft.value !== config.cases[draft.case]));
    }
    return {
        el, changes,
        setBusy(busy) { list.inert = busy; },
        showError(key, message) { rows.get(key)?.fields.showError(message); },
        update(config) {
            for (const [key, name] of cases) {
                const row = rows.get(key);
                if (!Number.isFinite(config?.cases[key])) {
                    row?.el.remove();
                    rows.delete(key);
                    continue;
                }
                const signature = JSON.stringify(selected(config, key));
                if (signature === row?.signature) continue;
                const fields = settingsFields(ctx.ui, config, key, onEdit);
                const box = h("fieldset", { class: "roi-plan-case" }, h("legend", { text: name }), fields.el);
                if (row) row.el.replaceWith(box);
                else if (key === "case1") list.prepend(box);
                else list.append(box);
                rows.set(key, { el: box, fields, signature });
            }
        }
    };
}

export function sensitivityControls(ctx) {
    const { ui, store, api } = ctx;
    const group = h("div", { class: "ui-screen-actions", role: "group", "aria-label": "CASE별 경계 검출 설정" });
    const buttons = new Map();
    for (const [key, name] of cases) {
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
        const fields = settingsFields(ui, config, key);
        let saving = false;
        await ui.dialog.open({
            title: name + " 경계 검출 설정",
            body: [fields.el, h("p", { class: "ui-muted", text: results
                ? "이 CASE의 분석 대상 이미지를 모두 다시 계산합니다."
                : "이 CASE의 모든 조건에 적용합니다. [분석 시작]을 누르면 선택한 값으로 계산합니다." })],
            actions: [{ label: "취소", value: false, kind: "quiet" },
                { label: results ? "적용하고 다시 분석" : "적용", value: true, kind: "primary" }],
            guardCancel: true,
            async beforeClose(apply) {
                if (saving) return false;
                const draft = fields.values();
                if (!apply || (draft.value === current && draft.method === config.methods[key] && draft.contrast === config.contrasts[key])) return true;
                saving = true;
                fields.setDisabled(true);
                try {
                    const r = await api.post("/api/settings/edge-sensitivity", draft);
                    store.set(r.view);
                    return true;
                } catch (err) {
                    return errorText(err);
                } finally {
                    saving = false;
                    fields.setDisabled(false);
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
                    const config = view.edge_sensitivity;
                    const choice = config.choices.find((option) => option.value === config.methods[key]);
                    const profile = config.contrast_choices.find((option) => option.value === config.contrasts[key]);
                    button.title = "결정립 명암 대비 · " + profile.label;
                    button.querySelector("span").textContent = name + " · " + choice.label + " 민감도 " + value;
                }
            }
        }
    };
}
