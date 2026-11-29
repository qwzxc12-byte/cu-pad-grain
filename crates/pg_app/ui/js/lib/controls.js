// 입력 부품: 단추, 글·숫자 입력칸, 선택, 켜고 끄기, 슬라이더(숫자 입력과 함께), 고르기 칸, 접는 칸, 도움말 풍선.
//
// 모든 부품에는 보이는 글자 이름표가 있다. 설명(hint)은 aria-describedby로 이어 화면 낭독기도 읽는다.
// 부품 함수는 요소를 돌려주거나, 값이 있는 부품은 { el, get(), set(v), ... } 를 돌려준다.

import { h, uid, clamp, on } from "./dom.js";
import { icon } from "./icons.js";
import { slidingPill } from "./motion.js";

/**
 * 단추.
 * @param {string} label 보이는 글자
 * @param {Function} [onClick]
 * @param {object} [o] { kind: "primary"|"danger"|"quiet"|"ghost", size: "small"|"big", icon: 아이콘 이름, title, disabled, pressed(누름 상태 단추) }
 */
export function button(label, onClick, o) {
    const opt = o || {};
    const b = h("button", {
        type: "button",
        class: [
            "ui-btn",
            opt.kind && "ui-btn--" + opt.kind,
            opt.size && "ui-btn--" + opt.size,
            opt.class
        ],
        title: opt.title || null,
        disabled: !!opt.disabled,
        "aria-pressed": opt.pressed === undefined ? null : String(!!opt.pressed),
        "aria-label": opt.ariaLabel || null
    }, opt.icon ? icon(opt.icon) : null, label ? h("span", { text: label }) : null);
    if (onClick) b.addEventListener("click", onClick);
    return b;
}

/** 아이콘만 있는 단추. 이름표(label)는 aria-label과 title로 넣는다(보이지 않으므로 반드시 준다). */
export function iconButton(iconName, label, onClick, o) {
    const opt = o || {};
    const b = h("button", {
        type: "button",
        class: ["ui-btn", "ui-btn--icon", opt.kind && "ui-btn--" + opt.kind, opt.class],
        "aria-label": label,
        title: label,
        disabled: !!opt.disabled
    }, icon(iconName));
    if (onClick) b.addEventListener("click", onClick);
    return b;
}

function fieldShell(o, control, controlId) {
    const hintId = o.hint ? uid("hint") : null;
    const errId = uid("err");
    const label = h("label", { class: "ui-field-label", htmlFor: controlId }, h("span", { text: o.label || "" }), o.help ? helpTip(o.help, o.label) : null);
    const hint = o.hint ? h("p", { class: "ui-field-hint", id: hintId, text: o.hint }) : null;
    const err = h("p", { class: "ui-field-error", id: errId, hidden: true });
    control.setAttribute("aria-describedby", [hintId, errId].filter(Boolean).join(" "));
    const el = h("div", { class: ["ui-field", o.inline && "ui-field--inline", o.class] }, label, control, hint, err);
    return {
        el,
        setError(text) {
            err.textContent = text || "";
            err.hidden = !text;
            if (text) control.setAttribute("aria-invalid", "true");
            else control.removeAttribute("aria-invalid");
        }
    };
}

/**
 * 글 입력칸.
 * @param {object} o { label, value, hint, help, placeholder, maxLength, onInput(v), onChange(v), width: "short"|"mid"|"long", multiline }
 * @returns {{el, input, get, set, setError, focus}}
 */
export function textField(o) {
    const id = uid("txt");
    const input = o.multiline
        ? h("textarea", { id, class: "ui-input ui-textarea", rows: o.rows || 3, placeholder: o.placeholder || "" })
        : h("input", { id, type: "text", class: ["ui-input", o.width && "ui-input--" + o.width], placeholder: o.placeholder || "", autocomplete: "off" });
    input.value = o.value === undefined || o.value === null ? "" : String(o.value);
    if (o.maxLength) input.setAttribute("maxlength", String(o.maxLength));
    const shell = fieldShell(o, input, id);
    if (o.onInput) input.addEventListener("input", () => o.onInput(input.value));
    if (o.onChange) input.addEventListener("change", () => o.onChange(input.value));
    return { el: shell.el, input, get: () => input.value, set: (v) => { input.value = v; }, setError: shell.setError, focus: () => input.focus() };
}

/**
 * 숫자 입력칸. 범위를 벗어나거나 숫자가 아니면 오류 문장을 보이고 onChange를 부르지 않는다.
 * @param {object} o { label, value, min, max, step, unit, hint, help, onChange(v), width }
 */
export function numberField(o) {
    const id = uid("num");
    const input = h("input", {
        id, type: "text", inputMode: "decimal", class: ["ui-input", "ui-input--num", o.width && "ui-input--" + o.width], autocomplete: "off"
    });
    input.value = o.value === undefined || o.value === null ? "" : String(o.value);
    const wrap = h("span", { class: "ui-input-unit" }, input, o.unit ? h("span", { class: "ui-unit", text: o.unit }) : null);
    const shell = fieldShell(o, input, id);
    shell.el.replaceChild(wrap, input);
    wrap.insertBefore(input, wrap.firstChild);
    function parse() {
        const t = input.value.trim().replace(",", ".");
        if (!t) return { error: "숫자를 넣어 주세요." };
        const v = Number(t);
        if (!Number.isFinite(v)) return { error: "숫자만 넣어 주세요(예: 2.5)." };
        if (o.min !== undefined && v < o.min) return { error: o.min + " 이상으로 넣어 주세요." };
        if (o.max !== undefined && v > o.max) return { error: o.max + " 이하로 넣어 주세요." };
        return { value: v };
    }
    input.addEventListener("change", () => {
        const r = parse();
        shell.setError(r.error || "");
        if (!r.error && o.onChange) o.onChange(r.value);
    });
    return {
        el: shell.el, input,
        get: () => { const r = parse(); return r.error ? null : r.value; },
        set: (v) => { input.value = v === null || v === undefined ? "" : String(v); shell.setError(""); },
        setError: shell.setError,
        validate: () => { const r = parse(); shell.setError(r.error || ""); return !r.error; }
    };
}

/**
 * 선택 상자.
 * @param {object} o { label, options: [{value, label, disabled}], value, hint, help, onChange(v) }
 */
export function select(o) {
    const id = uid("sel");
    const sel = h("select", { id, class: "ui-input ui-select" });
    function fill(options, value) {
        sel.textContent = "";
        for (const op of options || []) {
            sel.appendChild(h("option", { value: String(op.value), text: op.label, disabled: !!op.disabled }));
        }
        if (value !== undefined && value !== null) sel.value = String(value);
    }
    fill(o.options, o.value);
    const shell = fieldShell(o, sel, id);
    if (o.onChange) sel.addEventListener("change", () => o.onChange(sel.value));
    return { el: shell.el, select: sel, get: () => sel.value, set: (v) => { sel.value = String(v); }, setOptions: fill, setError: shell.setError };
}

/**
 * 켜고 끄기(스위치). 상태 글자("켜짐"/"꺼짐")를 늘 함께 보인다.
 * @param {object} o { label, checked, hint, help, onChange(bool), beforeChange(next) -> Promise<boolean>, onText="켜짐", offText="꺼짐", disabled }
 */
export function toggle(o) {
    const id = uid("tgl");
    const hintId = o.hint ? uid("hint") : null;
    let value = !!o.checked;
    const stateText = h("span", { class: "ui-switch-state" });
    const btn = h("button", {
        type: "button", id, role: "switch", class: "ui-switch", "aria-describedby": hintId, disabled: !!o.disabled
    }, h("span", { class: "ui-switch-track", "aria-hidden": "true" }, h("span", { class: "ui-switch-thumb" })), stateText);
    const labelEl = h("label", { class: "ui-field-label", htmlFor: id }, h("span", { text: o.label || "" }), o.help ? helpTip(o.help, o.label) : null);
    function paint() {
        btn.setAttribute("aria-checked", String(value));
        stateText.textContent = value ? (o.onText || "켜짐") : (o.offText || "꺼짐");
    }
    // beforeChange(next)가 있으면 그 결과(Promise<boolean>)가 참일 때만 바꾼다. 확인 창이 떠 있는 동안 켜진 것처럼 보이지 않게 한다.
    let pending = false;
    btn.addEventListener("click", async () => {
        if (pending) return;
        const next = !value;
        if (typeof o.beforeChange === "function") {
            pending = true;
            btn.setAttribute("aria-busy", "true");
            let ok = false;
            try { ok = await o.beforeChange(next); } catch (e) { ok = false; } finally {
                pending = false;
                btn.removeAttribute("aria-busy");
            }
            if (ok !== true) { paint(); return; }
        }
        value = next;
        paint();
        if (o.onChange) o.onChange(value);
    });
    paint();
    const el = h("div", { class: ["ui-field", "ui-field--switch", o.class] }, labelEl, btn, o.hint ? h("p", { class: "ui-field-hint", id: hintId, text: o.hint }) : null);
    return { el, button: btn, get: () => value, set: (v) => { value = !!v; paint(); }, setDisabled: (d) => { btn.disabled = !!d; } };
}

/** 고르기 칸(체크박스) 하나. */
export function checkbox(o) {
    const id = uid("chk");
    const input = h("input", { type: "checkbox", id, checked: !!o.checked, disabled: !!o.disabled });
    if (o.onChange) input.addEventListener("change", () => o.onChange(input.checked));
    const el = h("label", { class: ["ui-check", o.class], htmlFor: id }, input, h("span", { text: o.label || "" }));
    return { el, input, get: () => input.checked, set: (v) => { input.checked = !!v; } };
}

/**
 * 하나 고르기(라디오 묶음).
 * @param {object} o { label, options: [{value, label, desc}], value, onChange(v), inline }
 */
/* o.segmented: 짧은 선택지를 한 줄 막대로(고른 칸 뒤로 알약이 미끄러진다). 값·키보드는 보통 고르기와 같다. */
export function radioGroup(o) {
    const name = uid("rg");
    const legend = h("legend", { class: "ui-field-label", text: o.label || "" });
    const box = h("div", { class: ["ui-radios", o.inline && !o.segmented && "ui-radios--inline", o.segmented && "ui-radios--seg"] });
    const pill = o.segmented ? slidingPill(box, () => { const c = box.querySelector("input:checked"); return c ? c.closest("label") : null; }) : null;
    for (const op of o.options || []) {
        const id = uid("rd");
        const input = h("input", { type: "radio", id, name, value: String(op.value), checked: String(op.value) === String(o.value) });
        input.addEventListener("change", () => {
            if (pill) pill.sync();
            if (input.checked && o.onChange) o.onChange(op.value);
        });
        box.appendChild(h("label", { class: "ui-radio", htmlFor: id }, input,
            h("span", {}, h("span", { text: op.label }), op.desc ? h("span", { class: "ui-radio-desc", text: op.desc }) : null)));
    }
    const el = h("fieldset", { class: ["ui-fieldset", o.class] }, legend, box);
    return {
        el,
        get: () => { const c = box.querySelector("input:checked"); return c ? c.value : null; },
        set: (v) => { for (const i of box.querySelectorAll("input")) i.checked = i.value === String(v); if (pill) pill.sync(); }
    };
}

/**
 * 단추의 진행 표시: "busy"(돌아가는 표시) → "done"(✓, 잠깐 뒤 원래대로). 글자도 함께 바꿔 색·움직임만으로 알리지 않는다.
 * @param {HTMLButtonElement} b button()으로 만든 단추
 * @param {"busy"|"done"|null} state null이면 원래대로
 * @param {string} [label] 그동안 보일 글자
 */
export function buttonState(b, state, label) {
    const span = b.querySelector(":scope > span:not(.ui-btn-mark)");
    if (!b.dataset.label && span) b.dataset.label = span.textContent;
    const old = b.querySelector(":scope > .ui-btn-mark");
    if (old) old.remove();
    if (b._stateTimer) { clearTimeout(b._stateTimer); b._stateTimer = null; }
    b.classList.toggle("is-busy", state === "busy");
    b.classList.toggle("is-done", state === "done");
    if (state === "busy") b.setAttribute("aria-busy", "true");
    else b.removeAttribute("aria-busy");
    if (state) {
        // 글자가 바뀌어도 단추 폭이 줄었다 늘었다 하지 않게 한다.
        if (!b.style.minWidth) b.style.minWidth = b.offsetWidth + "px";
        b.prepend(h("span", { class: "ui-btn-mark", "aria-hidden": "true" }, state === "busy" ? h("span", { class: "ui-spinner" }) : icon("check")));
        if (span && label) span.textContent = label;
    } else {
        b.style.minWidth = "";
        if (span && b.dataset.label) span.textContent = b.dataset.label;
    }
    if (state === "done") b._stateTimer = setTimeout(() => buttonState(b, null), 1800);
}

/**
 * 슬라이더 + 숫자 입력칸 + 값 설명.
 * 키보드: 화살표(한 칸), PageUp/PageDown(10칸), Home/End(끝). 숫자 칸에 직접 넣어도 된다.
 * @param {object} o
 * @param {string} o.label 이름표(예: "경계 민감도")
 * @param {string} [o.hint] 한 줄 설명(예: "높이면 약한 경계까지 찾습니다.")
 * @param {number} o.min
 * @param {number} o.max
 * @param {number} [o.step=1]
 * @param {number} o.value
 * @param {string} [o.unit]
 * @param {(v:number) => string} [o.describe] 값마다 붙일 설명(예: v => v > 0.7 ? "약한 경계까지" : "뚜렷한 경계만")
 * @param {{value: number, label: string}} [o.reference] 비교할 값(예: 합격 설정). 눈금과 [되돌리기] 단추를 보인다.
 * @param {(v:number) => void} [o.onInput] 끄는 동안 계속
 * @param {(v:number) => void} [o.onChange] 놓았을 때·숫자를 넣었을 때 한 번(다시 분석은 여기서)
 * @param {(v:number) => string} [o.format] 숫자 표시(기본: step의 소수 자릿수)
 * @param {string} [o.help] 도움말 풍선 글
 */
export function slider(o) {
    const step = o.step || 1;
    const decimals = decimalsOf(step);
    const fmt = o.format || ((v) => v.toFixed(decimals));
    const rangeId = uid("rng");
    const numId = uid("rngn");
    const hintId = uid("hint");
    const descId = uid("desc");
    let value = snap(o.value);

    function snap(v) {
        const n = clamp(Number(v), o.min, o.max);
        const k = Math.round((n - o.min) / step);
        return Number(clamp(o.min + k * step, o.min, o.max).toFixed(decimals));
    }

    const range = h("input", {
        type: "range", id: rangeId, class: "ui-range", min: String(o.min), max: String(o.max), step: String(step),
        "aria-describedby": [o.hint ? hintId : null, descId].filter(Boolean).join(" ")
    });
    const num = h("input", {
        type: "text", id: numId, inputMode: "decimal", class: "ui-input ui-input--num ui-input--short", autocomplete: "off",
        "aria-label": (o.label || "") + " 숫자로 넣기"
    });
    const desc = h("p", { class: "ui-slider-desc", id: descId, "aria-live": "polite" });
    const err = h("p", { class: "ui-field-error", hidden: true, role: "alert" });
    const refTick = h("span", { class: "ui-slider-ref", "aria-hidden": "true" });
    const refBtn = o.reference ? button((o.reference.label || "기준") + " 값으로", () => commit(o.reference.value), { size: "small", kind: "ghost", icon: "undo" }) : null;

    function paint() {
        range.value = String(value);
        num.value = fmt(value);
        const pct = ((value - o.min) / (o.max - o.min || 1)) * 100;
        range.style.setProperty("--fill", pct + "%");
        range.setAttribute("aria-valuetext", fmt(value) + (o.unit ? " " + o.unit : "") + (o.describe ? ", " + o.describe(value) : ""));
        desc.textContent = o.describe ? o.describe(value) : "";
        desc.hidden = !o.describe;
        if (o.reference) {
            const rp = ((o.reference.value - o.min) / (o.max - o.min || 1)) * 100;
            refTick.style.setProperty("--at", clamp(rp, 0, 100) + "%");
            refTick.title = (o.reference.label || "기준") + ": " + fmt(o.reference.value);
            const same = Math.abs(o.reference.value - value) < step / 2;
            refBtn.disabled = same;
            el.classList.toggle("is-changed", !same);
        }
    }
    function commit(v) {
        const nv = snap(v);
        const changed = nv !== value;
        value = nv;
        paint();
        err.hidden = true;
        if (changed && o.onChange) o.onChange(value);
    }
    range.addEventListener("input", () => {
        value = snap(range.value);
        paint();
        if (o.onInput) o.onInput(value);
    });
    let lastCommitted = value;
    range.addEventListener("change", () => {
        if (value !== lastCommitted) {
            lastCommitted = value;
            if (o.onChange) o.onChange(value);
        }
    });
    num.addEventListener("change", () => {
        const t = num.value.trim().replace(",", ".");
        const v = Number(t);
        if (!t || !Number.isFinite(v)) {
            err.textContent = "숫자만 넣어 주세요.";
            err.hidden = false;
            num.value = fmt(value);
            return;
        }
        if (v < o.min || v > o.max) {
            err.textContent = fmt(o.min) + "~" + fmt(o.max) + " 사이로 넣어 주세요. 가장 가까운 값으로 맞췄습니다.";
            err.hidden = false;
        } else {
            err.hidden = true;
        }
        const before = value;
        value = snap(v);
        lastCommitted = value;
        paint();
        if (value !== before && o.onChange) o.onChange(value);
    });
    num.addEventListener("keydown", (e) => {
        if (e.key === "ArrowUp" || e.key === "ArrowDown") {
            e.preventDefault();
            const k = (e.shiftKey ? 10 : 1) * (e.key === "ArrowUp" ? 1 : -1);
            commit(value + k * step);
            lastCommitted = value;
        }
    });

    const head = h("div", { class: "ui-slider-head" },
        h("label", { class: "ui-field-label", htmlFor: rangeId }, h("span", { text: o.label || "" }), o.help ? helpTip(o.help, o.label) : null),
        h("span", { class: "ui-input-unit" }, num, o.unit ? h("span", { class: "ui-unit", text: o.unit }) : null)
    );
    const track = h("div", { class: "ui-slider-track" }, range, o.reference ? refTick : null);
    const scale = h("div", { class: "ui-slider-scale", "aria-hidden": "true" },
        h("span", { text: o.minLabel || fmt(o.min) }), h("span", { text: o.maxLabel || fmt(o.max) }));
    const el = h("div", { class: ["ui-field", "ui-slider", o.class] },
        head,
        o.hint ? h("p", { class: "ui-field-hint", id: hintId, text: o.hint }) : null,
        track, scale, desc, err,
        refBtn ? h("div", { class: "ui-slider-actions" }, refBtn) : null
    );
    paint();
    return {
        el,
        get: () => value,
        set: (v) => { value = snap(v); lastCommitted = value; paint(); },
        setReference: (ref) => { o.reference = ref; paint(); },
        setDisabled: (d) => { range.disabled = !!d; num.disabled = !!d; if (refBtn) refBtn.disabled = !!d; }
    };
}

function decimalsOf(step) {
    const t = String(step);
    const i = t.indexOf(".");
    return i < 0 ? 0 : t.length - i - 1;
}

/**
 * 접는 칸(예: "고급"). 브라우저의 <details>를 쓴다(키보드·화면 낭독기가 그대로 된다).
 * @param {object} o { title, open, hint, content, onToggle(open) }
 */
export function collapsible(o) {
    const sum = h("summary", { class: "ui-collapse-summary" }, icon("chevronRight", "ui-collapse-chevron"), h("span", { class: "ui-collapse-title", text: o.title || "" }),
        o.hint ? h("span", { class: "ui-collapse-hint", text: o.hint }) : null);
    const body = h("div", { class: "ui-collapse-body" }, o.content || null);
    const el = h("details", { class: ["ui-collapse", o.class], open: !!o.open }, sum, body);
    if (o.onToggle) el.addEventListener("toggle", () => o.onToggle(el.open));
    return { el, body, setOpen: (v) => { el.open = !!v; } };
}

let openTip = null;
/**
 * 도움말 풍선: "?" 단추를 누르면 설명이 뜨고, 다시 누르거나 Esc·바깥을 누르면 닫힌다.
 * @param {string|Node|Array} content 설명
 * @param {string} [topic] 무엇에 대한 도움말인지(화면 낭독기 이름표: "도움말: 경계 민감도")
 */
export function helpTip(content, topic) {
    const tipId = uid("tip");
    const btn = h("button", {
        type: "button", class: "ui-help-btn", "aria-expanded": "false", "aria-controls": tipId,
        "aria-label": "도움말" + (topic ? ": " + topic : ""), title: "도움말"
    }, h("span", { "aria-hidden": "true", text: "?" }));
    const tip = h("div", { class: "ui-help-pop", id: tipId, role: "note", hidden: true },
        typeof content === "string" ? h("p", { text: content }) : content);
    const wrap = h("span", { class: "ui-help" }, btn, tip);
    let offDoc = null;
    function close() {
        tip.hidden = true;
        btn.setAttribute("aria-expanded", "false");
        if (offDoc) { offDoc(); offDoc = null; }
        if (openTip === close) openTip = null;
    }
    function openIt() {
        if (openTip) openTip();
        tip.hidden = false;
        btn.setAttribute("aria-expanded", "true");
        openTip = close;
        // 화면 오른쪽 끝에서 잘리지 않게 왼쪽으로 펼친다.
        const r = btn.getBoundingClientRect();
        wrap.classList.toggle("is-left", r.left > window.innerWidth - 340);
        const onDoc = (e) => { if (!wrap.contains(e.target)) close(); };
        const onKey = (e) => { if (e.key === "Escape") { e.stopPropagation(); close(); btn.focus(); } };
        const a = on(document, "pointerdown", onDoc, true);
        const b = on(document, "keydown", onKey, true);
        offDoc = () => { a(); b(); };
    }
    btn.addEventListener("click", (e) => {
        e.preventDefault(); // label 안에 있을 때 연결된 입력칸이 눌리지 않게
        e.stopPropagation();
        if (tip.hidden) openIt(); else close();
    });
    return wrap;
}
