// 탭: 한 화면 안에서 내용을 나눠 보여 준다.
// 키보드: 탭 목록에서 ←/→로 옮기고 Home/End로 처음·끝. 옮기면 바로 그 탭이 열린다.
//
// const t = tabs({ label: "결과 보기", items: [{ id: "a", label: "요약", content: node }, ...], value: "a", onChange(id) })
// container.append(t.el); t.select("b"); t.panel("a") -> 그 탭의 내용 칸

import { h, uid } from "./dom.js";

/**
 * @param {object} o
 * @param {string} o.label 탭 묶음 이름(화면 낭독기용)
 * @param {Array<{id: string, label: string, content?: Node, badge?: string}>} o.items
 * @param {string} [o.value] 처음 열 탭
 * @param {(id: string) => void} [o.onChange]
 */
export function tabs(o) {
    const list = h("div", { class: "ui-tabs-list", role: "tablist", "aria-label": o.label || "탭" });
    const panels = h("div", { class: "ui-tabs-panels" });
    const btns = new Map();
    const pans = new Map();
    let current = null;

    for (const it of o.items) {
        const tabId = uid("tab");
        const panId = uid("tabp");
        const b = h("button", {
            type: "button", role: "tab", id: tabId, class: "ui-tab", "aria-controls": panId, "aria-selected": "false", tabIndex: -1
        }, h("span", { text: it.label }), it.badge ? h("span", { class: "ui-tab-badge", text: it.badge }) : null);
        const p = h("div", { role: "tabpanel", id: panId, class: "ui-tab-panel", "aria-labelledby": tabId, tabIndex: 0, hidden: true }, it.content || null);
        b.addEventListener("click", () => select(it.id, true));
        list.appendChild(b);
        panels.appendChild(p);
        btns.set(it.id, b);
        pans.set(it.id, p);
    }

    list.addEventListener("keydown", (e) => {
        const ids = Array.from(btns.keys());
        const i = ids.indexOf(current);
        let next = null;
        if (e.key === "ArrowRight") next = ids[(i + 1) % ids.length];
        else if (e.key === "ArrowLeft") next = ids[(i - 1 + ids.length) % ids.length];
        else if (e.key === "Home") next = ids[0];
        else if (e.key === "End") next = ids[ids.length - 1];
        if (next !== null) {
            e.preventDefault();
            select(next, true);
            btns.get(next).focus();
        }
    });

    function select(id, user) {
        if (!btns.has(id)) return;
        const changed = id !== current;
        current = id;
        for (const [k, b] of btns) {
            const on = k === id;
            b.setAttribute("aria-selected", String(on));
            b.tabIndex = on ? 0 : -1;
            pans.get(k).hidden = !on;
        }
        if (changed && user && o.onChange) o.onChange(id);
    }

    select(o.value && btns.has(o.value) ? o.value : o.items.length ? o.items[0].id : null, false);
    const el = h("div", { class: ["ui-tabs", o.class] }, list, panels);
    return {
        el,
        select: (id) => select(id, false),
        value: () => current,
        panel: (id) => pans.get(id) || null,
        setBadge(id, text) {
            const b = btns.get(id);
            if (!b) return;
            let badge = b.querySelector(".ui-tab-badge");
            if (!text) { if (badge) badge.remove(); return; }
            if (!badge) { badge = h("span", { class: "ui-tab-badge" }); b.appendChild(badge); }
            badge.textContent = text;
        }
    };
}
