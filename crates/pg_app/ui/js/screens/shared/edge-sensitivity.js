import { h, uid } from "../../lib/dom.js";
import { errorText } from "../../lib/api.js";

const cases = [["case1", "CASE 1"], ["case2", "CASE 2"]];

function selected(config, key) {
    return { case: key, method: config.methods[key], contrast: config.contrasts[key], value: config.cases[key],
        checkpoint: config.checkpoints?.[key] || "", weak_profile: !!config.weak_profiles?.[key] };
}

function changed(config, draft) {
    const saved = selected(config, draft.case);
    return !!draft.file || Object.keys(saved).some(key => draft[key] !== saved[key]);
}

export function saveBoundaryPlan(api, draft) {
    const { file, ...plan } = draft;
    if (!file) return api.post("/api/settings/edge-sensitivity", plan);
    return api.postBytes("/api/settings/edge-sensitivity/file", file, {
        headers: { "X-Boundary-Plan": encodeURIComponent(JSON.stringify(plan)) }
    });
}

function checkpointLabel(id) {
    const imported = /^local\/([0-9a-f]{64})--(.+)$/u.exec(id);
    return imported ? imported[2] + " · " + imported[1].slice(0, 8) : id;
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
    let files = config.checkpoint_files || [];
    let picked = null;
    const pending = "@selected";
    const checkpoint = ui.select({
        label: "가중치 파일", options: [],
        hint: "배포 가중치를 고르거나 PC에서 .pt 파일을 여세요. 적용한 파일은 다음 실행에도 목록에 표시됩니다.",
        onChange: onEdit
    });
    function updateFiles(nextFiles, value) {
        files = nextFiles;
        const options = files.map(name => ({ value: name, label: checkpointLabel(name) }));
        if (picked) options.push({ value: pending, label: picked.name + " · 선택한 파일" });
        if (!options.length) options.push({ value: "", label: "PC에서 파일을 선택하세요" });
        checkpoint.setOptions(options, options.some(option => option.value === value) ? value : options[0].value);
    }
    updateFiles(files, initial.checkpoint);
    const picker = h("input", { type: "file", accept: ".pt", hidden: true });
    const browse = ui.button("내 PC에서 .pt 열기", () => picker.click());
    picker.addEventListener("change", () => {
        const file = picker.files[0];
        if (!file) return;
        picker.value = "";
        if (!file.size || !file.name.toLowerCase().endsWith(".pt")) {
            checkpoint.setError("내용이 있는 .pt 가중치 파일을 선택하세요.");
            return;
        }
        picked = file;
        checkpoint.setError("");
        method.setError("");
        updateFiles(files, pending);
        onEdit();
    });
    const modelFields = h("div", {}, checkpoint.el, browse, picker);
    const profile = ui.select({
        label: "결정립 후처리", value: initial.weak_profile ? "weak" : "default",
        options: [{ value: "default", label: "기본 분석 설정" }, { value: "weak", label: "약경계 실험 설정" }],
        hint: "약경계 실험 설정은 논문 Cu 영상에서 비교한 병합 조건과 씨앗 깊이 0.5 px, 경계 팽창 0 px를 적용합니다.",
        onChange: onEdit
    });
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
        modelFields.hidden = value !== "ds_checkpoint";
        profile.el.hidden = !value.startsWith("ds_");
        hint.textContent = value === "ds_unet_initial"
            ? "학습 이력이 없는 모델로 실행합니다. 고정 시드로 초기화하며 결정립 경계 정확도는 검증되지 않았습니다. 로컬 PyTorch 환경이 필요합니다."
            : value === "ds_unet_adapted"
                ? "배포한 DS.pt와 best-head.pt로 실행합니다. 영상을 8방향으로 돌려 평균한 점수를 쓰고, 점수가 약한 영상은 문턱을 자동으로 낮춥니다. 로컬 PyTorch 환경이 필요합니다."
                : value === "ds_checkpoint"
                    ? "민감도 40은 파일에 저장된 경계 문턱을 사용합니다. 영상을 8방향으로 돌려 평균한 점수를 쓰고, 점수가 약한 영상은 문턱을 자동으로 낮춥니다."
                    : "";
        hint.hidden = !hint.textContent;
    }
    describe(initial.method);
    return {
        el: h("div", { class: "edge-fields" }, method.el, modelFields, profile.el, contrast.el, slider.el),
        updateFiles(next) {
            if (next && (next.length !== files.length || next.some((v, i) => v !== files[i]))) {
                updateFiles(next, checkpoint.get());
            }
        },
        showError(message) {
            const field = method.get() === "ds_checkpoint" ? checkpoint : method;
            field.setError(message);
            field.select.focus();
        },
        values: () => ({ case: key, method: method.get(), contrast: contrast.get(), value: slider.get(),
            checkpoint: method.get() === "ds_checkpoint" && checkpoint.get() !== pending ? checkpoint.get() : "",
            file: method.get() === "ds_checkpoint" && checkpoint.get() === pending ? picked : null,
            weak_profile: method.get().startsWith("ds_") && profile.get() === "weak" }),
        setDisabled(disabled) {
            browse.disabled = method.select.disabled = checkpoint.select.disabled = profile.select.disabled = contrast.select.disabled = disabled;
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
            changed(config, draft));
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
                if (signature === row?.signature) {
                    row.fields.updateFiles(config.checkpoint_files);
                    continue;
                }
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
                if (!apply || !changed(config, draft)) return true;
                saving = true;
                fields.setDisabled(true);
                try {
                    const r = await saveBoundaryPlan(api, draft);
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
                    const model = config.methods[key] === "ds_checkpoint" && config.checkpoints?.[key]
                        ? " (" + checkpointLabel(config.checkpoints[key]) + ")" : "";
                    button.title = "결정립 명암 대비 · " + profile.label;
                    button.querySelector("span").textContent = name + " · " + choice.label + model + " 민감도 " + value;
                }
            }
        }
    };
}
