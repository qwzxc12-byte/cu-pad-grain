import { h, uid } from "../../lib/dom.js";
import { errorText } from "../../lib/api.js";
import { downloadReview } from "../results/review.js";
import { resultHeaders } from "./images.js";

const cases = [["case1", "CASE 1"], ["case2", "CASE 2"]];

function selected(config, key) {
    return { case: key, method: config.methods[key], contrast: config.contrasts?.[key], value: config.cases?.[key],
        checkpoint: config.checkpoints?.[key] || "", weak_profile: !!config.weak_profiles?.[key] };
}

function changed(config, draft) {
    const saved = selected(config, draft.case);
    return !!draft.file || Object.keys(saved).some(key => draft[key] !== saved[key]);
}

export function saveBoundaryPlan(api, draft, view) {
    const { file, ...plan } = draft;
    if (view?.stage === "results") plan.version = String(view.result_version);
    if (view?.roi_key) plan.roi_key = view.roi_key;
    if (!file) return api.post("/api/settings/edge-sensitivity", plan);
    return api.postBytes("/api/settings/edge-sensitivity/file", file, {
        headers: { "X-Boundary-Plan": encodeURIComponent(JSON.stringify(plan)) }
    });
}

export const DEFAULT_R3 = "r3-ds384.pt";
export const FINAL_CU = "cu-grain-0.4.33-final.pt";

// 실제로 적용되는 설정만 보여 준다. 영역 쌍 방식은 민감도 슬라이더를 쓰지 않는다.
export function boundaryDescription(config, key, draft = selected(config, key)) {
    const {method, checkpoint, file, contrast, value, weak_profile} = draft;
    const detector = config.choices?.find(c => c.value === method)?.label || method;
    const model = file?.name || (checkpoint && checkpointLabel(checkpoint));
    if (method === "r3_ds_pair") {
        const rule = checkpoint === FINAL_CU && !file ? "영상별 경계 모델 선택" : "영역 쌍 병합 0.40";
        return [model || "가중치 선택 필요", rule].join(" · ");
    }
    const profile = config.contrast_choices?.find(c => c.value === contrast)?.label;
    return [detector, model, "민감도 " + value, profile, weak_profile && "약경계 실험 설정"].filter(Boolean).join(" · ");
}

// 한 배포 가중치가 손상돼도 다른 파일이나 직접 가져온 모델은 따로 확인한다.
export function checkpointIssue(key, status = document.getElementById("ai-diagnostics")?.dataset || {}) {
    if ((key===DEFAULT_R3 && status.r3Failed==="true") || (key===FINAL_CU && status.finalFailed==="true")) {
        return key+" 확인 실패 · 배포 파일을 복원하고 AI 환경을 다시 진단하거나 다른 모델을 선택하세요.";
    }
    return "";
}

export function boundaryIssue(draft, status = document.getElementById("ai-diagnostics")?.dataset || {}) {
    if (!(draft.method.startsWith("ds_") || draft.method==="r3_ds_pair")) return "";
    if (status.gpu==="checking") return "AI 환경을 확인하고 있습니다.";
    if (status.gpu==="unavailable") return "GPU를 사용할 수 없습니다. AI 환경을 다시 진단하거나 직접 Canny를 고르세요.";
    return draft.file ? "" : checkpointIssue(draft.checkpoint, status);
}

// ROI 설정과 최종 평가에서 같은 규칙으로 가중치 후보를 표시한다.
// PC에서 불러온 파일은 이름만으로 구조를 단정하지 않고, 적용 시 서버가 확인한다.
const unavailableForPair = new Set(["r3-convnext384.pt", "add900-e17.pt", "label192-real109.pt", "paper-unet.pt"]);

export function checkpointChoices(files, pair) {
    return files.filter(name => pair ? !unavailableForPair.has(name) : name !== FINAL_CU);
}

export function checkpointLabel(id) {
    if (id === FINAL_CU) return "Cu grain 0.4.33 · 최종 학습 모델";
    if (id === DEFAULT_R3) return "R3 DS 384 · 배포 기준";
    if (id === "r3-convnext384.pt") return "R3 ConvNeXt 384 · 비교용";
    const imported = /^local\/([0-9a-f]{64})--(.+)$/u.exec(id);
    return imported ? imported[2] + " · " + imported[1].slice(0, 8) : id;
}

export function preferredCheckpoint(choices, pair) {
    // 기본 모델이 없어도 0.4.33이나 사용자 가중치로 자동 교체하지 않는다.
    if (pair) return choices.includes(DEFAULT_R3) ? DEFAULT_R3 : "";
    return choices[0] || "";
}

function settingsFields(ui, config, key, onEdit = () => {}) {
    const initial = selected(config, key);
    const hint = h("p", { id: uid("method-help"), class: "ui-field-hint", role: "status" });
    const method = ui.select({
        label: "경계 검출 방법", options: config.choices.map(option => option.value === "ds_unet_initial"
            ? {...option, label: option.label + " (정확도 미검증)"} : option), value: initial.method,
        onChange(value) {
            const active = checkpoint.get();
            if (active) remembered.set(currentMethod, active);
            currentMethod = value;
            updateFiles(files, remembered.get(value));
            method.setError(""); checkpoint.setError(""); onEdit();
        }
    });
    method.select.setAttribute("aria-describedby", method.select.getAttribute("aria-describedby") + " " + hint.id);
    method.el.append(hint);
    let files = config.checkpoint_files || [];
    const pickedByMethod = new Map();
    const pending = "@selected";
    let currentMethod = initial.method;
    const remembered = new Map();
    if (initial.checkpoint) remembered.set(initial.method, initial.checkpoint);
    const checkpoint = ui.select({
        label: "가중치 파일", options: [],
        hint: "배포 모델을 고르거나 PC의 .pt 파일을 여세요. 적용한 파일은 다음 실행에도 목록에 표시됩니다.",
        onChange() { checkpoint.setError(""); describe(currentMethod); onEdit(); }
    });
    function updateFiles(nextFiles, value) {
        files = nextFiles;
        const pair = currentMethod === "r3_ds_pair";
        const choices = checkpointChoices(files, pair);
        const options = choices.map(name => ({ value: name, label: checkpointLabel(name) }));
        const picked = pickedByMethod.get(currentMethod);
        if (picked) options.push({ value: pending, label: picked.name + " · 선택한 파일" });
        // 새로 읽거나 검출 방법을 잠시 바꿔도 선택한 파일을 다른 모델로 대체하지 않는다.
        if (value && !options.some(o => o.value === value)) {
            options.unshift({ value, label: checkpointLabel(value) + " · 파일을 찾을 수 없습니다" });
        }
        const preferred = preferredCheckpoint(choices, pair);
        if (!preferred) options.unshift({ value: "", label: pair ? "R3 DS 계보의 가중치를 선택하세요" : "PC에서 파일을 선택하세요" });
        checkpoint.setOptions(options, value || preferred || "");
        describe(currentMethod);
    }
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
        pickedByMethod.set(currentMethod, file);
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
        const pair = value === "r3_ds_pair";
        modelFields.hidden = value !== "ds_checkpoint" && !pair;
        slider.el.hidden = contrast.el.hidden = pair;
        profile.el.hidden = !value.startsWith("ds_");
        hint.textContent = pair && checkpoint.get() === DEFAULT_R3
            ? (files.includes(DEFAULT_R3)
                ? "분석 기본값은 R3 DS 384입니다. CUDA GPU에서 경계를 찾고 문턱 0.40으로 영역 쌍을 병합합니다."
                : "R3 DS 기본 파일이 없습니다. cu-ds-model/checkpoints/r3-ds384.pt를 복원하거나 다른 가중치 또는 Canny를 선택하세요.")
            : pair && checkpoint.get() === FINAL_CU
            ? (files.includes(FINAL_CU)
                ? "최종 모델 파일은 " + FINAL_CU + "입니다. 적용할 때 SHA-256을 확인합니다. 영상 특성에 따라 현미경 경계 모델이나 인접 화소 모델을 사용합니다."
                : "선택한 0.4.33 최종 모델이 없습니다. 배포 폴더를 확인하거나 가중치를 다시 선택하세요.")
            : pair && !checkpoint.get()
                ? "R3 DS 기본 파일을 찾을 수 없습니다. 사용할 가중치 또는 다른 분석 방법을 선택하세요."
            : value === "ds_unet_initial"
            ? "학습 이력이 없는 모델로 실행합니다. 고정 시드로 초기화하며 결정립 경계 정확도는 검증되지 않았습니다. 로컬 PyTorch 환경이 필요합니다."
            : value === "ds_unet_adapted"
                ? "배포한 DS.pt와 best-head.pt로 실행합니다. 영상을 8방향으로 돌려 평균한 점수를 쓰고, 점수가 약한 영상은 문턱을 자동으로 낮춥니다. 로컬 PyTorch 환경이 필요합니다."
                : value === "ds_checkpoint"
                    ? "민감도 40은 파일에 저장된 경계 문턱을 사용합니다. 영상을 8방향으로 돌려 평균한 점수를 쓰고, 점수가 약한 영상은 문턱을 자동으로 낮춥니다."
                    : pair ? "기본 대비 보정과 병합 문턱 0.4를 사용합니다. R3 DS 배포 가중치 또는 이 모델에서 이어 학습한 DS 파일을 선택하세요. 반환된 영역으로 결정립 크기를 측정합니다." : "";
        hint.hidden = !hint.textContent;
    }
    updateFiles(files, initial.checkpoint);
    return {
        el: h("div", { class: "edge-fields" }, method.el, modelFields, profile.el, contrast.el, slider.el),
        updateFiles(next) {
            if (next && (next.length !== files.length || next.some((v, i) => v !== files[i]))) {
                updateFiles(next, checkpoint.get());
            }
        },
        showError(message) {
            const field = modelFields.hidden ? method : checkpoint;
            field.setError(message);
            field.select.focus();
        },
        values: () => ({ case: key, method: method.get(),
            contrast: method.get() === "r3_ds_pair" ? initial.contrast : contrast.get(),
            value: method.get() === "r3_ds_pair" ? initial.value : slider.get(),
            checkpoint: !modelFields.hidden && checkpoint.get() !== pending ? checkpoint.get() : "",
            file: !modelFields.hidden && checkpoint.get() === pending ? pickedByMethod.get(currentMethod) : null,
            weak_profile: method.get() === "r3_ds_pair" ? initial.weak_profile : method.get().startsWith("ds_") && profile.get() === "weak" }),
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
    const status=h("div",{class:"roi-model-status"});
    const summary=h("summary",{text:"경계 검출 방법과 가중치 변경"});
    const detail=h("details",{class:"roi-model-detail"},summary,
        h("p",{class:"ui-muted",text:"같은 CASE의 모든 조건에 적용합니다. [분석 시작]을 누르면 선택한 설정이 저장됩니다."}),list);
    const el = ctx.ui.section({class:"roi-options"},status,detail);
    function changes(config) {
        if (!config) return [];
        return [...rows.values()].map(row => row.fields.values()).filter(draft =>
            Number.isFinite(config.cases[draft.case]) &&
            changed(config, draft));
    }
    return {
        el, changes,
        describe(config) {
            status.replaceChildren();
            for (const [key,name] of cases) {
                const row=rows.get(key);
                if(!row||row.el.hidden)continue;
                const d=row.fields.values();
                const desc=[name, boundaryDescription(config, key, d)];
                if(changed(config,d))desc.push("적용 전");
                status.appendChild(h("div",{text:desc.join(" · ")}));
                if (d.method==="r3_ds_pair"&&!d.file&&!d.checkpoint)detail.open=true;
            }
        },
        validate(config) {
            for (const { fields } of rows.values()) {
                const draft = fields.values();
                if (!Number.isFinite(config?.cases[draft.case])) continue;
                if (["r3_ds_pair","ds_checkpoint"].includes(draft.method) && !draft.file &&
                    (!draft.checkpoint || !config.checkpoint_files?.includes(draft.checkpoint))) {
                    detail.open=true;
                    fields.showError("사용할 가중치 파일을 확인하거나 다른 경계 검출 방법을 선택하세요.");
                    return false;
                }
            }
            return true;
        },
        setBusy(busy) { list.inert = busy; },
        showError(key, message) { detail.open=true;rows.get(key)?.fields.showError(message); },
        update(config) {
            for (const [key, name] of cases) {
                const row = rows.get(key);
                if (!Number.isFinite(config?.cases[key])) {
                    // 다시 넣을 때 CASE별 임시 선택을 복구한다.
                    if (row) row.el.hidden = true;
                    continue;
                }
                const signature = JSON.stringify(selected(config, key));
                if (signature === row?.signature) {
                    row.el.hidden = false;
                    row.fields.updateFiles(config.checkpoint_files);
                    continue;
                }
                const fields = settingsFields(ctx.ui, config, key, onEdit);
                const box = h("fieldset", { class: "roi-plan-case", "data-case":key }, h("legend", { text: name }), fields.el);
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
        const reviewed = (view.images || []).filter(im => im.case === key)
            .reduce((n, im) => n + (im.review_count || 0), 0);
        const saveReview = ui.button("대조 기록 JSON 저장", async () => {
            saveReview.disabled = true;
            try {
                const data = await api.get("/api/intercept-review", {headers:resultHeaders(view.result_version)});
                downloadReview(view.result_version, data);
            } catch (err) { ui.toast.error(err); }
            finally { saveReview.disabled = false; }
        });
        let saving = false;
        await ui.dialog.open({
            title: name + " 경계 검출 설정",
            body: [fields.el, ...(results && reviewed ? [ui.notice({
                tone:"warn", title:"이 CASE에 수동 대조 "+reviewed+"건이 있습니다",
                body:"설정을 바꾸면 새 분석과 맞지 않는 대조는 통계와 보고서에서 빠집니다. 상세 기록은 JSON으로 남길 수 있습니다.",
                actions:[saveReview]
            })] : []), h("p", { class: "ui-muted", text: results
                ? "이 CASE의 분석 대상 이미지를 모두 다시 계산합니다."
                : "이 CASE의 모든 조건에 적용합니다. [분석 시작]을 누르면 선택한 값으로 계산합니다." })],
            actions: [{ label: "취소", value: false, kind: "quiet" },
                { label: results ? "적용하고 다시 분석" : "적용", value: true, kind: "primary" }],
            guardCancel: true,
            async beforeClose(apply) {
                if (saving) return false;
                const draft = fields.values();
                if (!apply || !changed(config, draft)) return true;
                if (["r3_ds_pair","ds_checkpoint"].includes(draft.method) && !draft.file &&
                    !config.checkpoint_files?.includes(draft.checkpoint)) return "사용할 가중치 파일을 선택하세요.";
                const issue = boundaryIssue(draft);
                if (issue) return issue;
                saving = true;
                fields.setDisabled(true);
                try {
                    const r = await saveBoundaryPlan(api, draft, view);
                    store.set(r.view);
                    return true;
                } catch (err) {
                    if (err.status === 409) await store.refresh().catch(() => {});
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
                    button.title = name + " 경계 검출 설정 변경";
                    button.querySelector("span").textContent = name + " · " + boundaryDescription(config, key);
                }
            }
        }
    };
}
