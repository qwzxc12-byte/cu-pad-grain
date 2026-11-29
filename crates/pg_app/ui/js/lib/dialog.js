// 대화 상자: 확인, 입력, 사유 고르기, 자유 내용. 모두 Promise를 돌려준다.
//
// if (await dialog.confirm({ title: "이미지 빼기", message: "...", okText: "빼기", danger: true })) { ... }
// const name = await dialog.prompt({ title: "조건 이름", label: "새 이름", value: "A" });   // 취소하면 null
// const r = await dialog.chooseReason({ title: "비교에서 빼기", reasons: [{ value: "pad_fail", label: "pad 인식 실패" }] });
//   // r = { reason: "pad_fail", note: "..." } 또는 null
//
// - 브라우저의 <dialog>(showModal)를 쓴다: 뒤 화면은 눌리지 않고, Esc를 누르면 취소로 닫힌다.
// - 닫히면 열기 전에 초점이 있던 곳으로 초점을 돌려준다.

import { h, uid, focusables } from "./dom.js";
import { icon } from "./icons.js";

/**
 * 대화 상자를 연다(다른 함수들의 바탕).
 * @param {object} o
 * @param {string} o.title 제목
 * @param {Node|string|Array} [o.body] 내용
 * @param {Array<{label: string, value: any, kind?: "primary"|"danger"|"quiet", disabled?: boolean}>} [o.actions]
 *        단추들(왼쪽부터). 누르면 그 value로 닫힌다. 기본은 [닫기].
 * @param {any} [o.cancelValue] Esc나 X로 닫을 때 돌려줄 값(기본 null)
 * @param {(value: any) => boolean|string|Promise<boolean|string>} [o.beforeClose] 단추로 닫기 전에 검사.
 *        false나 문자열(오류 문장)을 돌려주면 닫지 않는다.
 * @param {boolean} [o.guardCancel] 참이면 Esc나 X로 닫을 때도 beforeClose(cancelValue)를 거친다.
 * @param {"normal"|"wide"|"sheet"} [o.size] sheet는 오른쪽에서 나오는 넓은 칸(도움말 등)
 * @param {(api: {close: Function, dialog: HTMLDialogElement, setError: Function}) => void} [o.onOpen]
 * @returns {Promise<any>}
 */
export function open(o) {
    return new Promise((resolve) => {
        const titleId = uid("dlg-title");
        const errId = uid("dlg-err");
        const prevFocus = document.activeElement;
        const dlg = h("dialog", {
            class: ["ui-dialog", o.size === "wide" && "ui-dialog--wide", o.size === "sheet" && "ui-dialog--sheet"],
            "aria-labelledby": titleId
        });
        const err = h("p", { class: "ui-dialog-error", id: errId, role: "alert", hidden: true });
        const closeX = h("button", { type: "button", class: "ui-dialog-x", "aria-label": "닫기", title: "닫기 (Esc)" }, icon("close"));
        const head = h("div", { class: "ui-dialog-head" }, h("h2", { class: "ui-dialog-title", id: titleId, text: o.title || "" }), closeX);
        const body = h("div", { class: "ui-dialog-body" }, o.body || null);
        const actions = (o.actions && o.actions.length ? o.actions : [{ label: "닫기", value: null, kind: "primary" }]);
        const foot = h("div", { class: "ui-dialog-foot" });
        let done = false;

        // 오류 줄: 한 번 보인 뒤에는 글을 지워도 자리를 남겨 둔다(내용이 위아래로 튀어 누르려던 곳이 빗나가지 않게).
        let errShown = false;
        function setError(text) {
            err.textContent = text || "";
            if (text) {
                errShown = true;
                err.hidden = false;
                err.classList.remove("is-empty");
            } else if (errShown) {
                err.classList.add("is-empty");
            } else {
                err.hidden = true;
            }
        }

        function finish(value) {
            if (done) return;
            done = true;
            if (dlg.open) dlg.close();
            dlg.remove();
            if (prevFocus && typeof prevFocus.focus === "function" && document.contains(prevFocus)) prevFocus.focus();
            resolve(value);
        }

        for (const a of actions) {
            const b = h("button", {
                type: "button",
                class: ["ui-btn", a.kind === "primary" && "ui-btn--primary", a.kind === "danger" && "ui-btn--danger", a.kind === "quiet" && "ui-btn--quiet"],
                text: a.label,
                disabled: !!a.disabled,
                dataset: { primary: a.kind === "primary" || a.kind === "danger" ? "1" : null }
            });
            b.addEventListener("click", async () => {
                if (o.beforeClose) {
                    const ok = await o.beforeClose(a.value);
                    if (ok === false) return;
                    if (typeof ok === "string") { setError(ok); return; }
                }
                finish(a.value);
            });
            foot.appendChild(b);
        }
        // Esc나 X로 닫기. guardCancel이면 이때도 beforeClose를 거친다(저장 안 한 고침을 버릴지 묻는 창 등).
        let cancelling = false;
        async function cancel() {
            const v = o.cancelValue === undefined ? null : o.cancelValue;
            if (o.guardCancel && o.beforeClose) {
                if (cancelling) return;
                cancelling = true;
                let ok;
                try { ok = await o.beforeClose(v); } finally { cancelling = false; }
                if (ok === false) return;
                if (typeof ok === "string") { setError(ok); return; }
            }
            finish(v);
        }
        closeX.addEventListener("click", () => cancel());
        // Esc: 브라우저가 cancel을 보낸다. 우리가 직접 닫아 값을 정한다.
        dlg.addEventListener("cancel", (e) => {
            e.preventDefault();
            cancel();
        });

        // 값을 고치면(글 입력, 고르기, 확인란) 앞서 보인 오류는 더 맞지 않으므로 지운다. 단추를 다시 누르면 다시 검사한다.
        const clearOnEdit = (e) => {
            if (!err.textContent) return;
            setError("");
            const t = e.target;
            if (t && t.removeAttribute && t.getAttribute("aria-invalid") === "true") t.removeAttribute("aria-invalid");
        };
        body.addEventListener("input", clearOnEdit);
        body.addEventListener("change", clearOnEdit);

        dlg.append(head, body, err, foot);
        document.body.appendChild(dlg);
        dlg.showModal();
        // 첫 초점: 내용 안의 첫 입력칸, 없으면 위험하지 않은 주 단추, 없으면 취소 쪽 단추, 없으면 첫 단추.
        // 위험 단추([끝내기]·[지우기])에는 처음 초점을 두지 않는다(Enter 한 번에 데이터를 잃지 않게).
        const input = body.querySelector("input:not([type=hidden]):not([disabled]), textarea, select");
        const primary = foot.querySelector("[data-primary='1']:not(.ui-btn--danger)");
        const safe = foot.querySelector(".ui-btn--quiet");
        const first = input || primary || safe || focusables(dlg)[0];
        if (first) first.focus();
        if (o.onOpen) o.onOpen({ close: finish, dialog: dlg, setError });
    });
}

/**
 * 확인 창. 확인을 누르면 true, 취소·Esc는 false.
 * @param {object} o { title, message(문자열이나 Node, 배열 가능), okText="확인", cancelText="취소", danger=false }
 */
export async function confirm(o) {
    const msg = Array.isArray(o.message) ? o.message : [o.message];
    const body = msg.map((m) => (typeof m === "string" ? h("p", { text: m }) : m));
    const v = await open({
        title: o.title || "확인",
        body,
        actions: [
            { label: o.cancelText || "취소", value: false, kind: "quiet" },
            { label: o.okText || "확인", value: true, kind: o.danger ? "danger" : "primary" }
        ],
        cancelValue: false
    });
    return v === true;
}

/**
 * 글 한 줄 입력. 확인하면 입력한 글(앞뒤 빈칸 뺌), 취소하면 null.
 * @param {object} o { title, message, label, value, placeholder, okText, maxLength=120, validate(text) -> 오류 문장|null }
 */
export async function prompt(o) {
    const inputId = uid("dlg-in");
    const hintId = uid("dlg-hint");
    const input = h("input", {
        type: "text", id: inputId, class: "ui-input", value: o.value || "", placeholder: o.placeholder || "",
        autocomplete: "off", maxlength: String(o.maxLength || 120), "aria-describedby": o.hint ? hintId : null
    });
    const body = [
        o.message ? h("p", { text: o.message }) : null,
        h("div", { class: "ui-field" },
            h("label", { class: "ui-field-label", htmlFor: inputId, text: o.label || "입력" }),
            input,
            o.hint ? h("p", { class: "ui-field-hint", id: hintId, text: o.hint }) : null
        )
    ];
    let current = null;
    const v = await open({
        title: o.title || "입력",
        body,
        actions: [
            { label: o.cancelText || "취소", value: false, kind: "quiet" },
            { label: o.okText || "확인", value: true, kind: "primary" }
        ],
        cancelValue: false,
        beforeClose(val) {
            if (!val) return true;
            const text = input.value.trim();
            const bad = typeof o.validate === "function" ? o.validate(text) : !text ? "글을 입력해 주세요." : null;
            if (bad) {
                input.setAttribute("aria-invalid", "true");
                input.focus();
                return bad;
            }
            current = text;
            return true;
        },
        onOpen({ dialog }) {
            input.select();
            // 입력칸에서 Enter = 확인
            input.addEventListener("keydown", (e) => {
                if (e.key === "Enter" && !e.isComposing) {
                    e.preventDefault();
                    const ok = dialog.querySelector("[data-primary='1']");
                    if (ok) ok.click();
                }
            });
        }
    });
    return v ? current : null;
}

/**
 * 정해진 사유 가운데 하나 고르기(+ 메모). 확인하면 { reason, note }, 취소하면 null.
 * @param {object} o
 * @param {string} o.title
 * @param {string} [o.message]
 * @param {Array<{value: string, label: string, desc?: string, needsNote?: boolean}>} o.reasons
 * @param {string} [o.noteLabel] 메모 칸 이름표(기본 "메모")
 * @param {boolean} [o.noteRequired] 메모를 꼭 적게 할지(사유별 needsNote도 있다)
 * @param {string} [o.okText]
 * @param {boolean} [o.danger]
 */
export async function chooseReason(o) {
    const group = uid("dlg-reason");
    const noteId = uid("dlg-note");
    const list = h("div", { class: "ui-reasons", role: "radiogroup", "aria-label": o.title || "사유" });
    for (const r of o.reasons || []) {
        const id = uid("dlg-r");
        const descId = r.desc ? uid("dlg-rd") : null;
        list.appendChild(h("label", { class: "ui-reason", htmlFor: id },
            h("input", { type: "radio", name: group, id, value: r.value, "aria-describedby": descId }),
            h("span", { class: "ui-reason-text" },
                h("span", { class: "ui-reason-label", text: r.label }),
                r.desc ? h("span", { class: "ui-reason-desc", id: descId, text: r.desc }) : null
            )
        ));
    }
    const note = h("textarea", { id: noteId, class: "ui-input ui-textarea", rows: 3, maxlength: "500" });
    const body = [
        o.message ? h("p", { text: o.message }) : null,
        list,
        h("div", { class: "ui-field" },
            h("label", { class: "ui-field-label", htmlFor: noteId, text: (o.noteLabel || "메모") + (o.noteRequired ? " (꼭 적기)" : " (적지 않아도 됩니다)") }),
            note
        )
    ];
    let result = null;
    const v = await open({
        title: o.title || "사유 고르기",
        body,
        actions: [
            { label: o.cancelText || "취소", value: false, kind: "quiet" },
            { label: o.okText || "확인", value: true, kind: o.danger ? "danger" : "primary" }
        ],
        cancelValue: false,
        beforeClose(val) {
            if (!val) return true;
            const picked = list.querySelector("input:checked");
            if (!picked) {
                const first = list.querySelector("input");
                if (first) first.focus();
                return "사유를 하나 골라 주세요.";
            }
            const r = (o.reasons || []).find((x) => x.value === picked.value) || {};
            const text = note.value.trim();
            if ((o.noteRequired || r.needsNote) && !text) {
                note.focus();
                return "이 사유는 메모를 적어야 합니다.";
            }
            result = { reason: picked.value, note: text };
            return true;
        }
    });
    return v ? result : null;
}

export const dialog = { open, confirm, prompt, chooseReason };
