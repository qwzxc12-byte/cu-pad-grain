// 1 입력: 파일·폴더 넣기 -> 시편(CASE) 고르기 -> (CASE 1이면) 분석 고르기 -> [다음].
// 서버 단계 collect. 꼴은 crates/pg_app/API.md 4.1절.
//
// 조건은 폴더 이름으로 서버가 정한다. 화면은 한 줄로만 보인다.
// 시편·분석을 바꾸면 바로 /api/setup으로 보낸다(서버 보기가 늘 지금 고른 값을 말하게).

import { h, clear } from "../lib/dom.js";
import { errorText } from "../lib/api.js";
import { DEFAULT_R3, checkpointLabel } from "./shared/edge-sensitivity.js";

export const title = "1 입력";
export const help = [
    {
        title: "1 입력",
        items: [
            "TIFF 파일이나 폴더를 끌어 놓거나 [파일]·[폴더]로 고릅니다. 폴더 이름이 조건 이름이 됩니다.",
            "시편을 고릅니다. 장비 정보로 알아낸 시편이 미리 골라져 있습니다.",
            "CASE 1은 분석도 고릅니다: 결정 size만, 또는 joint void와 결정 size를 함께 잽니다.",
            "장비 정보가 없는 이미지가 있으면 픽셀 크기(nm/px)를 한 번 넣습니다. 이미지마다 다르면 아래 줄에 따로 넣습니다.",
            "CASE 2로 고른 이미지에 장비 보정 기록이 없으면, 장비가 높이를 보정했는지 고릅니다. 모르면 [모름]을 고르세요(보고서에 '장비 보정 여부 미확인'으로 남습니다).",
            "[다음]을 누르면 프로그램이 분석 영역(ROI)을 찾습니다."
        ]
    }
];

const CASES = [
    { value: "case1", label: "CASE 1 접합 pad", desc: "정면에서 찍은 이미지" },
    { value: "case2", label: "CASE 2 FIB 구조물", desc: "52° 비스듬히 찍은 이미지" }
];
const ANALYSES = [
    { value: "grain", label: "결정 size", desc: "grain 크기만 잽니다" },
    { value: "joint", label: "joint void + 결정 size", desc: "접합선 위아래 grain 크기와 접합면 void를 함께 잽니다" }
];

let S = null;

export async function mount(container, ctx) {
    S = { ctx, root: container, uploading: false, upResult: null, choiceSig: "", pixelField: null, pixelPending: null, nexting: false };
    const v0 = ctx.store.get() || {};
    if (v0.stage && v0.stage !== "collect" && ctx.params && ctx.params.back) {
        await moveBack();
    }
    build();
    paint(ctx.store.get() || {});
    ctx.subscribe((v) => paint(v || {}));
}

export function unmount() {
    S = null;
}

// ── 뼈대 ──
function build() {
    const { ui } = S.ctx;
    S.lockBox = h("div", { class: "in-lock" });
    S.dz = ui.dropZone({
        onFiles: (r) => uploadAll(r),
        title: "TIFF 파일이나 폴더를 여기에 끌어 놓으세요",
        hint: "폴더 이름이 조건 이름이 됩니다.",
        fileButton: "파일",
        folderButton: "폴더"
    });
    S.upBox = h("div", { class: "in-upload", role: "status", "aria-live": "polite" });
    S.summary = h("div", { class: "in-summary" });
    S.tools = h("div", { class: "in-tools" });
    S.modelNote = h("div", { class: "in-final" },
        h("strong", { text: checkpointLabel(DEFAULT_R3) }), h("code", { text: DEFAULT_R3 }),
        h("p", { text: "기본 경계 인식은 R3 DS + 영역 쌍 병합입니다. CUDA GPU가 필요합니다. 다음 단계에서 0.4.33 가중치나 Canny로 바꿀 수 있습니다." }));
    S.imagesSec = ui.section({ title: "이미지" }, S.dz.el, S.upBox, S.summary, S.tools, S.modelNote);
    S.choiceBox = h("div", { class: "in-choice" });
    S.scaleBox = h("div", { class: "in-scale" });
    S.choiceSec = ui.section({ title: "시편과 분석" }, S.choiceBox, S.scaleBox);
    S.nextBtn = ui.button("다음", () => goNext(), { kind: "primary", size: "big", icon: "arrowRight" });
    S.reasons = h("ul", { class: "in-reasons" });
    S.nextRow = h("div", { class: "in-next" }, S.reasons, S.nextBtn);
    S.root.append(
        ui.screenHeader({ title: "1 입력", lead: "이미지를 넣고 시편을 고른 뒤 [다음]을 누르세요." }),
        S.lockBox, S.imagesSec, S.choiceSec, S.nextRow
    );
}

function paint(v) {
    if (!S) return;
    const { ui } = S.ctx;
    const collect = !v.stage || v.stage === "collect";
    const images = Array.isArray(v.images) ? v.images : [];
    const conds = Array.isArray(v.conditions) ? v.conditions : [];

    // 다른 단계에서 이 화면을 연 경우: 고치려면 1단계로 되돌린다.
    clear(S.lockBox);
    if (!collect) {
        S.lockBox.appendChild(ui.notice({
            tone: "info",
            title: "이미지와 시편은 정해 두었습니다",
            body: "파일이나 시편을 바꾸려면 [입력 고치기]를 누르세요.",
            actions: [ui.button("입력 고치기", () => moveBack()), ui.button("지금 단계로", () => S.ctx.go(S.ctx.store.nav().stage), { kind: "ghost" })]
        }));
    }
    S.dz.el.hidden = !collect;
    S.modelNote.hidden = !collect || images.length > 0;
    S.tools.hidden = !collect;
    S.nextRow.hidden = !collect;
    S.choiceSec.hidden = !collect || !images.length;
    S.dz.el.classList.toggle("ui-drop--compact", images.length > 0);
    // 주 단추는 화면에 하나: 이미지가 없으면 [파일], 있으면 [다음].
    const fileBtn = S.dz.el.querySelector(".ui-drop-actions .ui-btn");
    if (fileBtn) fileBtn.classList.toggle("ui-btn--primary", !images.length);
    S.nextBtn.classList.toggle("ui-btn--primary", images.length > 0);

    paintUpload();
    paintSummary(v, images, conds);
    paintTools(images);
    if (collect && images.length) {
        paintChoice(v, conds);
        paintScale(images);
    }
    paintNext(v);
}

// ── 올리기 ──
async function uploadAll(r) {
    if (!S || S.uploading) return;
    const ctx = S.ctx;
    const files = r.files || [];
    const res = { total: files.length, ok: 0, skip: 0, fail: [], ignored: (r.skipped || []).length, truncated: !!r.truncated };
    if (!files.length) {
        S.upResult = res;
        paintUpload();
        return;
    }
    S.uploading = true;
    S.upResult = null;
    const bar = ctx.ui.progressBar({ label: "올리기", max: files.length });
    clear(S.upBox);
    S.upBox.appendChild(bar.el);
    for (let i = 0; i < files.length; i++) {
        if (!S) return;
        const it = files[i];
        bar.set(i, files.length + "개 중 " + (i + 1) + "번째 올리는 중");
        const rel = it.path.indexOf("/") >= 0 ? it.path : "";
        try {
            await ctx.api.postBytes("/api/upload", it.file, { name: it.file.name, headers: { "X-Rel-Path": encodeURIComponent(rel) } });
            res.ok += 1;
        } catch (err) {
            if (err && err.code === "already_uploaded") res.skip += 1;
            else res.fail.push({ path: it.path, msg: errorText(err) });
            if (err && err.offline) break;
        }
    }
    if (!S) return;
    S.uploading = false;
    S.upResult = res;
    if (res.ok && !res.fail.length) S.dz.done();
    try { await ctx.store.refresh(); } catch (e) { /* 연결 줄이 알린다 */ }
    paintUpload();
}

function paintUpload() {
    if (!S || S.uploading) return;
    clear(S.upBox);
    const r = S.upResult;
    if (!r) return;
    const parts = [];
    if (r.ok) parts.push(r.ok + "개 넣음");
    if (r.skip) parts.push("이미 넣은 파일 " + r.skip + "개 건너뜀");
    if (r.ignored) parts.push("그림 파일이 아닌 " + r.ignored + "개 뺌");
    if (r.fail.length) parts.push("못 넣음 " + r.fail.length + "개");
    if (!parts.length) parts.push("넣을 TIFF 파일이 없었습니다.");
    S.upBox.appendChild(h("p", { class: ["in-upload-line", r.fail.length && "is-fail"], text: parts.join(" · ") }));
    if (r.truncated) S.upBox.appendChild(h("p", { class: "in-upload-line is-fail", text: "파일이 너무 많아 앞의 일부만 넣었습니다." }));
    if (r.fail.length) {
        S.upBox.appendChild(h("ul", { class: "in-fail" }, r.fail.slice(0, 20).map((f) =>
            h("li", {}, h("span", { class: "in-fail-name", text: f.path }), h("span", { text: " " + f.msg })))));
    }
}

// ── 넣은 이미지 요약(한두 줄) ──
function paintSummary(v, images, conds) {
    clear(S.summary);
    if (!images.length) return;
    const line = h("p", { class: "in-conds" },
        h("span", { class: "in-conds-label", text: "조건 " + conds.length + "개 · 모두 " + images.length + "장: " }),
        h("span", { text: conds.map((c) => c.name + " " + c.image_count + "장").join(" · ") }));
    S.summary.appendChild(line);
    const out = images.filter((im) => im.excluded);
    if (out.length) {
        S.summary.appendChild(h("p", { class: "in-out" },
            h("span", { class: "in-out-label", text: "자동으로 뺀 이미지 " + out.length + "장: " }),
            h("span", { text: out.map((im) => im.file_name + "(" + im.excluded.reason + ")").join(", ") })));
    }
    for (const w of Array.isArray(v.warnings) ? v.warnings : []) {
        if (typeof w === "string" && w) S.summary.appendChild(h("p", { class: "in-warn", text: w }));
    }
}

function paintTools(images) {
    const { ui } = S.ctx;
    clear(S.tools);
    if (!images.length) {
        S.tools.appendChild(ui.button("예시 이미지로 해 보기", () => loadExample(), { kind: "ghost", size: "small" }));
    } else {
        S.tools.appendChild(ui.button("모두 지우기", () => clearAll(), { kind: "ghost", size: "small", icon: "trash" }));
    }
}

async function loadExample() {
    await post("/api/example", {}, "예시 이미지를 넣는 중입니다…");
}

async function clearAll() {
    const ok = await S.ctx.ui.dialog.confirm({
        title: "넣은 이미지를 모두 지울까요?",
        message: "올린 이미지와 고른 값이 모두 사라집니다.",
        okText: "모두 지우기", danger: true
    });
    if (!ok || !S) return;
    S.upResult = null;
    await post("/api/images/clear", {}, "지우는 중입니다…");
}

// ── 시편·분석·픽셀 크기 ──
function paintChoice(v, conds) {
    const sig = JSON.stringify([conds.map((c) => [c.id, c.name, c.image_count, c.case, c.analysis, c.case_chosen, c.auto_mixed, c.case_mixed, c.missing_case, c.unknown_case, c.cases]), v.pixel && [v.pixel.needed, v.pixel.bulk]]);
    if (sig === S.choiceSig) return;
    S.choiceSig = sig;
    const { ui } = S.ctx;
    const keepPixel = S.pixelField;
    clear(S.choiceBox);
    const cases = new Set(conds.map((c) => c.case || ""));
    const mixed = conds.some((c) => c.auto_mixed);
    if (mixed || (conds.length > 1 && cases.size > 1)) {
        // 조건마다 시편이 다르거나 한 조건에 섞여 있으면 조건마다 한 줄.
        S.choiceBox.appendChild(h("p", { class: "in-choice-lead", text: mixed ? "한 조건에 시편이 섞여 있습니다. 그대로 두면 장비 정보대로 나눠서 잽니다." : "조건마다 시편이 다릅니다. 조건마다 확인해 주세요." }));
        const list = h("div", { class: "in-cond-rows" });
        for (const c of conds) {
            const row = h("div", { class: "in-cond-row" },
                h("p", { class: "in-cond-name" }, h("span", { text: c.name }), h("span", { class: "in-cond-count", text: " " + c.image_count + "장" + caseCounts(c) + (c.case_chosen ? " · 사용자가 고름" : "") })),
                h("div", { class: "in-cond-cases" },
                    ui.radioGroup({
                        label: c.name + " 시편", segmented: true, class: "in-cond-case",
                        options: (c.auto_mixed ? [{ value: "auto", label: "장비 정보대로" }] : []).concat(CASES.map((x) => ({ value: x.value, label: x.label }))),
                        value: c.case_chosen || !c.auto_mixed ? c.case : "auto",
                        onChange: (val) => setup({ condition: c.id, case: val })
                    }).el,
                    c.auto_mixed && !c.case_chosen && c.unknown_case ? h("div", { class: "in-cond-missing" },
                        h("p", { class: "in-cond-fixed", text: "장비 정보가 없는 이미지 " + c.unknown_case + "장의 시편" }),
                        ui.radioGroup({
                            label: c.name + " 장비 정보 없는 이미지의 시편", segmented: true, class: "in-cond-case",
                            options: CASES.map((x) => ({ value: x.value, label: x.label })), value: c.missing_case,
                            onChange: (val) => setup({ condition: c.id, missing_case: val })
                        }).el) : null),
                (c.case === "case1" || (c.cases || []).some((x) => x.case === "case1")) ? ui.radioGroup({
                    label: c.name + " 분석", segmented: true, class: "in-cond-analysis",
                    options: ANALYSES.map((x) => ({ value: x.value, label: x.label })), value: c.analysis,
                    onChange: (val) => setup({ condition: c.id, analysis: val })
                }).el : h("p", { class: "in-cond-fixed", text: "결정 size" }));
            list.appendChild(row);
        }
        S.choiceBox.appendChild(list);
    } else {
        const c = conds[0] || {};
        S.choiceBox.appendChild(ui.radioGroup({
            label: "시편", options: CASES, value: c.case, class: "in-case",
            onChange: (val) => setup({ case: val })
        }).el);
        if (c.case === "case1") {
            S.choiceBox.appendChild(ui.radioGroup({
                label: "분석", options: ANALYSES, value: c.analysis, class: "in-analysis",
                onChange: (val) => setup({ analysis: val })
            }).el);
        }
    }
    const px = v.pixel || {};
    if (px.needed > 0 || (px.value !== null && px.value !== undefined)) {
        const field = keepPixel || ui.numberField({
            label: "픽셀 크기", unit: "nm/px", min: 0.001, max: 1000000, width: "short", value: px.value,
            onChange: (x) => { S.pixelPending = postPixel(x); }
        });
        S.pixelField = field;
        const hint = field.el.querySelector(".in-pixel-hint") || h("p", { class: "ui-field-hint in-pixel-hint" });
        hint.textContent = px.needed > 0
            ? "장비 정보가 없는 이미지 " + (px.bulk || px.needed) + "장에 같은 값을 씁니다. 따로 넣은 이미지는 바꾸지 않습니다."
            : "장비 정보가 없는 이미지에 쓴 값입니다(따로 넣은 이미지 빼고 " + (px.bulk || 0) + "장).";
        field.el.appendChild(hint);
        S.choiceBox.appendChild(h("div", { class: "in-pixel" }, field.el));
    } else {
        S.pixelField = null;
    }
}

// 한 조건에 시편이 섞였을 때의 장수 글자.
function caseCounts(c) {
    const list = Array.isArray(c.cases) ? c.cases : [];
    if (list.length < 2) return "";
    const name = { case1: "CASE 1", case2: "CASE 2" };
    return " (" + list.map((x) => (name[x.case] || "시편 모름") + " " + x.count + "장").join(", ") + ")";
}

const DEVICE_ANSWERS = [
    { value: "yes", label: "보정함" },
    { value: "no", label: "보정하지 않음" },
    { value: "unknown", label: "모름" }
];

// ── 이미지별 픽셀 크기·장비 보정 ──
// 넣는 중인 칸이 지워지지 않게, 물을 이미지 목록이 바뀔 때만 다시 그리고 그 밖에는 값만 맞춘다.
function paintScale(images) {
    const { ui } = S.ctx;
    const pxImgs = images.filter((im) => im.pixel && im.pixel.ask);
    const devImgs = images.filter((im) => im.device && im.device.ask);
    const showPx = pxImgs.length > 1;
    const rows = images.filter((im) => (showPx && pxImgs.includes(im)) || (devImgs.length > 0 && devImgs.includes(im)));
    const sig = JSON.stringify([showPx, rows.map((im) => [im.ref, im.pixel.ask, im.device.ask])]);
    if (sig !== S.scaleSig) {
        S.scaleSig = sig;
        S.scaleRows = new Map();
        S.deviceAll = null;
        clear(S.scaleBox);
        if (devImgs.length > 1) {
            S.deviceAll = ui.radioGroup({
                label: "장비가 저장할 때 높이를 보정했습니까? (아래 " + devImgs.length + "장 모두)", segmented: true, class: "in-device-all",
                options: DEVICE_ANSWERS, onChange: (val) => post("/api/device-correction", { answer: val })
            });
            S.scaleBox.appendChild(S.deviceAll.el);
        }
        for (const im of rows) {
            const row = { px: null, dev: null, info: h("span", { class: "in-scale-info" }) };
            const el = h("div", { class: "in-scale-row" }, h("p", { class: "in-scale-name" }, h("span", { text: im.path || im.file_name }), row.info));
            if (showPx && im.pixel.ask) {
                row.px = ui.numberField({
                    label: "픽셀 크기", unit: "nm/px", min: 0.001, max: 1000000, width: "short", value: im.pixel.value,
                    onChange: (x) => { S.pixelPending = postPixel(x, im.ref); }
                });
                el.appendChild(row.px.el);
            }
            if (im.device.ask) {
                row.dev = ui.radioGroup({
                    label: "장비 높이 보정", segmented: true, class: "in-device",
                    options: DEVICE_ANSWERS, value: im.device.answer,
                    onChange: (val) => post("/api/device-correction", { ref: im.ref, answer: val })
                });
                el.appendChild(row.dev.el);
            }
            S.scaleRows.set(im.ref, row);
            S.scaleBox.appendChild(el);
        }
    }
    for (const im of rows) {
        const row = S.scaleRows.get(im.ref);
        if (row.px && document.activeElement !== row.px.input) row.px.set(im.pixel.value);
        if (row.dev) row.dev.set(im.device.answer);
        const p = im.pixel;
        row.info.textContent = Number.isFinite(p.w_nm) && Number.isFinite(p.h_nm)
            ? "  가로 " + Number(p.w_nm.toPrecision(4)) + " × 세로 " + Number(p.h_nm.toPrecision(4)) + " nm/px" + (im.device.unverified ? " · 장비 보정 여부 미확인" : "")
            : Number.isFinite(p.w_nm) ? "" : "  픽셀 크기 필요";
    }
    if (S.deviceAll) {
        const all = new Set(devImgs.map((im) => im.device.answer));
        S.deviceAll.set(all.size === 1 ? devImgs[0].device.answer : null);
    }
}

async function setup(body) {
    await post("/api/setup", body);
}

async function postPixel(x, ref) {
    try {
        const r = await S.ctx.api.post("/api/pixel-size", ref ? { ref, pixel_size_nm: x } : { pixel_size_nm: x });
        if (S && r && r.view) S.ctx.store.set(r.view);
    } catch (err) {
        if (S) S.ctx.ui.toast.error(err);
    }
}

// ── [다음] ──
function paintNext(v) {
    clear(S.reasons);
    const n = v.next || {};
    const images = Array.isArray(v.images) ? v.images : [];
    if (!images.length) {
        S.reasons.appendChild(h("li", { text: "이미지를 넣어 주세요." }));
        return;
    }
    if (n.can === false) {
        for (const r of Array.isArray(n.reasons) ? n.reasons : []) S.reasons.appendChild(h("li", { text: r }));
    }
}

async function goNext() {
    if (!S || S.nexting || S.uploading) return;
    const ctx = S.ctx;
    S.nexting = true;
    try {
        // 픽셀 크기 칸에 넣고 바로 [다음]을 눌렀으면 그 값을 먼저 보낸다.
        if (S.pixelPending) await S.pixelPending;
        let v = ctx.store.get() || {};
        if (S.pixelField) {
            const x = S.pixelField.get();
            const cur = v.pixel ? v.pixel.value : null;
            if (x !== null && x !== cur) { await postPixel(x); v = ctx.store.get() || {}; }
            else if (x === null && v.pixel && v.pixel.bulk > 0 && v.pixel.needed > 0) S.pixelField.validate();
        }
        const n = v.next || {};
        if (!(v.images || []).length) { ctx.ui.toast.info("이미지를 먼저 넣어 주세요."); return; }
        if (n.can === false) {
            ctx.ui.toast.info((n.reasons || []).join(" ") || "아직 다음으로 갈 수 없습니다.");
            return;
        }
        ctx.setBusy("ROI를 찾는 중입니다…");
        S.nextBtn.disabled = true;
        const r = await ctx.api.post("/api/stage", { to: "roi" });
        if (r && r.view) ctx.store.set(r.view);
        await ctx.go("roi");
    } catch (err) {
        if (S) ctx.ui.toast.error(err);
    } finally {
        if (S) {
            S.nexting = false;
            S.nextBtn.disabled = false;
            ctx.setBusy(null);
        }
    }
}

// ── 공통 ──
async function moveBack() {
    const ctx = S.ctx;
    ctx.setBusy("1 입력으로 돌아가는 중입니다…");
    try {
        const r = await ctx.api.post("/api/stage", { to: "collect" });
        if (r && r.view) ctx.store.set(r.view);
    } catch (err) {
        ctx.ui.toast.error(err);
    } finally {
        ctx.setBusy(null);
    }
}

async function post(path, body, busyText) {
    const ctx = S.ctx;
    if (busyText) ctx.setBusy(busyText);
    try {
        const r = await ctx.api.post(path, body);
        if (S && r && r.view) ctx.store.set(r.view);
        return r;
    } catch (err) {
        if (S) ctx.ui.toast.error(err);
        return null;
    } finally {
        if (busyText && S) ctx.setBusy(null);
    }
}
