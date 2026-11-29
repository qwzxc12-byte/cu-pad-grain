// 알림(토스트): 화면 왼쪽 아래(상태 줄과 아래 막대 위, 낮은 창에서는 맨 아래)에 잠깐 뜨는 짧은 글.
// 대화 상자가 떠 있는 동안에는 보이지 않는다(base.css).
//
// toast.success("설정을 확정했습니다.")
// toast.warn("CD와 맞지 않는 이미지가 2장 있습니다.", { action: { label: "보기", onClick: fn } })
// toast.error(err)              // ApiError나 문자열. 오류는 12초 뒤 사라진다(마우스를 올리거나 초점이 있으면 남는다).
//
// 종류마다 아이콘과 글자("완료", "주의", "오류")를 함께 붙인다(색에만 기대지 않는다).
// 알림 글 위를 눌러도 그 아래 단추가 눌린다(닫기·동작 단추만 알림이 받는다). 화면을 옮기면 오류 알림은 닫는다.

import { h, clear } from "./dom.js";
import { icon } from "./icons.js";
import { errorText } from "./api.js";

const KINDS = {
    success: { icon: "check", word: "완료", ms: 4000 },
    info: { icon: "info", word: "알림", ms: 5000 },
    warn: { icon: "warn", word: "주의", ms: 8000 },
    // 오류는 닫을 때까지 남는다(README의 약속). 이유를 놓치면 다시 볼 곳이 없기 때문이다.
    error: { icon: "error", word: "오류", ms: 0 }
};
const MAX_VISIBLE = 4;
/** 낮은 창(높이 900 이하, base.css의 같은 조건)에서는 알림이 아래 막대 위로 높이 쌓여 내용을 가리지 않게 2개까지 둔다. */
const MAX_VISIBLE_LOW = 2;

function maxVisible() {
    return window.innerHeight <= 900 ? MAX_VISIBLE_LOW : MAX_VISIBLE;
}

let region = null;
let politeLive = null;
let alertLive = null;

function ensureRegion() {
    if (region && document.body.contains(region)) return region;
    region = h("div", { class: "ui-toasts", "aria-label": "알림" });
    // 화면 낭독기용 알림 자리: 토스트 자체는 시각용이고, 글은 여기로 읽어 준다.
    politeLive = h("div", { class: "u-sr-only", "aria-live": "polite" });
    alertLive = h("div", { class: "u-sr-only", role: "alert" });
    document.body.append(region, politeLive, alertLive);
    return region;
}

function announce(text, assertive) {
    const el = assertive ? alertLive : politeLive;
    if (!el) return;
    el.textContent = "";
    // 같은 글이 이어 와도 다시 읽히게 한 박자 쉬고 넣는다.
    setTimeout(() => { el.textContent = text; }, 30);
}

/**
 * 알림을 띄운다.
 * @param {"success"|"info"|"warn"|"error"} kind
 * @param {string|Error} message
 * @param {object} [opts]
 * @param {number} [opts.ms] 사라질 때까지 밀리초(0이면 닫을 때까지)
 * @param {{label: string, onClick: Function}} [opts.action] 단추 하나
 * @returns {{close: Function}}
 */
export function show(kind, message, opts) {
    const k = KINDS[kind] ? kind : "info";
    const def = KINDS[k];
    const o = opts || {};
    const text = typeof message === "string" ? message : errorText(message);
    const root = ensureRegion();

    const closeBtn = h("button", { type: "button", class: "ui-toast-close", "aria-label": "알림 닫기", title: "닫기" }, icon("close"));
    const body = h("div", { class: "ui-toast-body" },
        h("strong", { class: "ui-toast-word", text: def.word }),
        h("span", { class: "ui-toast-text", text })
    );
    const el = h("div", { class: ["ui-toast", "ui-toast--" + k], dataset: { kind: k } }, icon(def.icon, "ui-toast-icon"), body);
    if (o.action && o.action.label) {
        body.appendChild(h("button", {
            type: "button",
            class: "ui-btn ui-btn--small",
            text: o.action.label,
            on: { click: () => { close(); if (typeof o.action.onClick === "function") o.action.onClick(); } }
        }));
    }
    el.appendChild(closeBtn);

    let timer = null;
    let closed = false;
    function close() {
        if (closed) return;
        closed = true;
        if (timer) clearTimeout(timer);
        el.classList.add("is-leaving");
        setTimeout(() => el.remove(), 160);
    }
    closeBtn.addEventListener("click", close);
    // 동작 단추가 있는 알림도 누를 시간을 주려고 닫을 때까지 남긴다.
    const ms = o.ms !== undefined ? o.ms : (o.action ? 0 : def.ms);
    // 대화 상자가 떠 있는 동안에는 떠 있는 알림이 숨겨지므로(base.css) 시간을 세지 않는다. 닫힌 뒤에 다시 센다.
    function tick() {
        if (closed) return;
        if (topDialog()) { timer = setTimeout(tick, 500); return; }
        close();
    }
    function arm() {
        if (ms > 0) timer = setTimeout(tick, ms);
    }
    // 닫기·동작 단추에 마우스를 올리거나 초점이 있는 동안에는 사라지지 않는다(읽는 중일 수 있다).
    // 알림 글 자체는 누름을 받지 않으므로(아래 단추가 눌린다) 단추에서만 멈춘다.
    el.addEventListener("mouseover", () => { if (timer) clearTimeout(timer); timer = null; });
    el.addEventListener("mouseout", (e) => { if (!closed && !timer && !el.contains(e.relatedTarget)) arm(); });
    el.addEventListener("focusin", () => { if (timer) clearTimeout(timer); timer = null; });
    el.addEventListener("focusout", (e) => { if (!closed && !timer && !el.contains(e.relatedTarget)) arm(); });
    el._close = close;

    root.appendChild(el);
    // 넘치면 오래된 것부터 닫는다. 오류는 사용자가 읽어야 하므로 완료·알림을 먼저 닫는다.
    while (root.children.length > maxVisible()) {
        const kids = Array.from(root.children);
        const victim = kids.find((c) => c !== el && c.dataset && c.dataset.kind !== "error") || kids[0];
        victim.remove();
    }
    arm();
    // 대화 상자 안에서 하던 일의 결과(오류·주의 등)는 그 대화 상자 안에도 한 줄로 보인다(떠 있는 알림은 숨겨지므로).
    const dlg = topDialog();
    if (dlg) noteInDialog(dlg, k, def, text, ms);
    announce(def.word + ": " + text, k === "error");
    return { close };
}

/** 지금 맨 위에 떠 있는 대화 상자(없으면 null). */
function topDialog() {
    const list = document.querySelectorAll("dialog[open]");
    return list.length ? list[list.length - 1] : null;
}

/**
 * 대화 상자 안의 알림 줄(단추 줄 바로 위). 대화 상자 내용을 가리지 않고 그 흐름 안에 들어간다.
 * 오류는 대화 상자가 닫힐 때까지 남고, 나머지는 알림 시간이 지나면 사라진다. 한 번에 2줄까지.
 */
function noteInDialog(dlg, k, def, text, ms) {
    let box = dlg.querySelector(":scope > .ui-dialog-notes");
    if (!box) {
        box = h("div", { class: "ui-dialog-notes", role: "status" });
        const foot = dlg.querySelector(":scope > .ui-dialog-foot");
        if (foot) dlg.insertBefore(box, foot); else dlg.appendChild(box);
    }
    const line = h("p", { class: ["ui-dialog-note", "ui-dialog-note--" + k] }, icon(def.icon, "ui-dialog-note-icon"),
        h("strong", { text: def.word }), h("span", { text }));
    box.appendChild(line);
    while (box.children.length > 2) box.firstElementChild.remove();
    if (k !== "error" && ms > 0) setTimeout(() => line.remove(), ms);
}

/** 떠 있는 알림을 모두 닫는다. */
export function clearAll() {
    if (region) clear(region);
}

/** 떠 있는 오류 알림만 닫는다(화면을 옮길 때 쓴다: 앞 화면의 오류가 새 화면을 가리지 않게). */
export function clearErrors() {
    if (!region) return;
    for (const el of Array.from(region.children)) {
        if (el.dataset && el.dataset.kind === "error") {
            if (typeof el._close === "function") el._close(); else el.remove();
        }
    }
}

export const toast = {
    show,
    success: (m, o) => show("success", m, o),
    info: (m, o) => show("info", m, o),
    warn: (m, o) => show("warn", m, o),
    error: (m, o) => show("error", m, o),
    clearAll,
    clearErrors
};
