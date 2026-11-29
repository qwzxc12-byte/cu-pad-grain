// 조건 칸: 이미지 카드를 조건 칸 사이로 옮겨 공정 조건을 묶는다.
//
// const b = conditionBoard({
//   buckets: [{ id: "none", title: "아직 안 묶음", fixed: true }, { id: "c1", title: "조건 A" }],
//   items:   [{ id: "img1", bucket: "none", title: "die1.tif", sub: "A/die1.tif", chips: [statusChip("case_needed")] }],
//   onMove(ids, toBucket) { ... },       // 서버에 알리고, 새 자료로 b.update(...)
//   onRename(bucketId) {}, onRemove(bucketId) {}, onAdd() {}
// });
//
// - 끌어 놓기: 카드를 다른 칸으로 끈다. 고른 카드(체크)가 있으면 고른 카드를 모두 옮긴다.
// - 키보드 대안: 카드의 [옮기기] 단추 -> 옮길 칸 목록. 카드에 초점이 있을 때 Alt+←/→로 옆 칸으로.
// - 부품은 스스로 자료를 바꾸지 않는다. 콜백을 받은 쪽이 update()로 새 자료를 넣는다.
// - 이름(title, sub)은 textContent로만 넣는다.

import { h, clear, uid } from "./dom.js";
import { icon } from "./icons.js";

const DRAG_TYPE = "application/x-pg-cards";

/**
 * @param {object} o
 * @param {Array<{id: string, title: string, note?: string, fixed?: boolean}>} o.buckets fixed=true면 이름 바꾸기·지우기 단추가 없다
 * @param {Array<{id: string, bucket: string, title: string, sub?: string, chips?: Node[]}>} o.items
 * @param {(ids: string[], toBucket: string) => void} o.onMove
 * @param {(bucketId: string) => void} [o.onRename]
 * @param {(bucketId: string) => void} [o.onRemove]
 * @param {() => void} [o.onAdd]
 * @param {string} [o.addLabel]
 * @param {string} [o.label] 전체 이름(화면 낭독기용)
 */
export function conditionBoard(o) {
    let buckets = o.buckets || [];
    let items = o.items || [];
    const selected = new Set();
    const status = h("p", { class: "u-sr-only", "aria-live": "polite" });
    const grid = h("div", { class: "ui-board-grid" });
    const el = h("div", { class: ["ui-board", o.class], role: "group", "aria-label": o.label || "조건 칸" }, grid, status);
    let openMenu = null;

    function say(text) {
        status.textContent = "";
        setTimeout(() => { status.textContent = text; }, 20);
    }

    function idsFor(itemId) {
        return selected.has(itemId) ? items.filter((it) => selected.has(it.id)).map((it) => it.id) : [itemId];
    }

    function move(ids, to) {
        const target = buckets.find((b) => b.id === to);
        if (!target || !ids.length) return;
        const moving = ids.filter((id) => { const it = items.find((x) => x.id === id); return it && it.bucket !== to; });
        if (!moving.length) return;
        for (const id of moving) selected.delete(id);
        say(moving.length + "장을 '" + target.title + "' 칸으로 옮깁니다.");
        o.onMove(moving, to);
    }

    function closeMenu() {
        if (openMenu) { openMenu.remove(); openMenu = null; }
    }

    function showMenu(anchor, itemId) {
        closeMenu();
        const ids = idsFor(itemId);
        const cur = (items.find((x) => x.id === itemId) || {}).bucket;
        const menuId = uid("menu");
        const menu = h("div", { class: "ui-menu", role: "menu", id: menuId, "aria-label": "옮길 칸 고르기" });
        for (const b of buckets) {
            const mi = h("button", { type: "button", role: "menuitem", class: "ui-menu-item", disabled: b.id === cur && ids.length === 1 },
                h("span", { text: b.title }), b.id === cur ? h("span", { class: "ui-menu-note", text: "(지금 칸)" }) : null);
            mi.addEventListener("click", () => {
                closeMenu();
                refocus = itemId; // 다시 그린 뒤 옮긴 카드에 초점을 둔다
                anchor.focus();
                move(ids, b.id);
            });
            menu.appendChild(mi);
        }
        menu.addEventListener("keydown", (e) => {
            const list = Array.from(menu.querySelectorAll(".ui-menu-item:not([disabled])"));
            const i = list.indexOf(document.activeElement);
            if (e.key === "ArrowDown") { e.preventDefault(); list[(i + 1) % list.length].focus(); }
            else if (e.key === "ArrowUp") { e.preventDefault(); list[(i - 1 + list.length) % list.length].focus(); }
            else if (e.key === "Escape" || e.key === "Tab") { e.preventDefault(); closeMenu(); anchor.focus(); }
        });
        anchor.parentElement.appendChild(menu);
        openMenu = menu;
        const first = menu.querySelector(".ui-menu-item:not([disabled])");
        if (first) first.focus();
        setTimeout(() => {
            const off = (e) => { if (openMenu === menu && !menu.contains(e.target) && e.target !== anchor) closeMenu(); document.removeEventListener("pointerdown", off, true); };
            document.addEventListener("pointerdown", off, true);
        }, 0);
    }

    function card(it) {
        const chk = h("input", { type: "checkbox", class: "ui-card-check", checked: selected.has(it.id), "aria-label": it.title + " 고르기" });
        chk.addEventListener("change", () => {
            if (chk.checked) selected.add(it.id); else selected.delete(it.id);
            c.classList.toggle("is-selected", chk.checked);
            paintCounts();
        });
        const moveBtn = h("button", { type: "button", class: "ui-btn ui-btn--small ui-btn--ghost ui-card-move", "aria-haspopup": "menu", "aria-label": it.title + " 옮기기" },
            h("span", { text: "옮기기" }), icon("chevronDown"));
        moveBtn.addEventListener("click", () => showMenu(moveBtn, it.id));
        const c = h("li", {
            class: ["ui-card", selected.has(it.id) && "is-selected"], draggable: true, tabIndex: 0,
            dataset: { id: it.id }, "aria-label": it.title + (it.sub ? ", " + it.sub : "")
        },
            h("span", { class: "ui-card-grip", "aria-hidden": "true" }, icon("grip")),
            chk,
            h("span", { class: "ui-card-text" },
                h("span", { class: "ui-card-title", text: it.title }),
                it.sub ? h("span", { class: "ui-card-sub", text: it.sub }) : null,
                it.chips && it.chips.length ? h("span", { class: "ui-chip-row" }, it.chips) : null),
            h("span", { class: "ui-card-tools" }, moveBtn)
        );
        c.addEventListener("dragstart", (e) => {
            const ids = idsFor(it.id);
            e.dataTransfer.setData(DRAG_TYPE, JSON.stringify(ids));
            e.dataTransfer.setData("text/plain", ids.length + "장");
            e.dataTransfer.effectAllowed = "move";
            el.classList.add("is-dragging");
            for (const id of ids) { const n = grid.querySelector(".ui-card[data-id='" + cssEscape(id) + "']"); if (n) n.classList.add("is-lifted"); }
        });
        c.addEventListener("dragend", () => {
            el.classList.remove("is-dragging");
            for (const n of grid.querySelectorAll(".is-lifted")) n.classList.remove("is-lifted");
            for (const n of grid.querySelectorAll(".is-over")) n.classList.remove("is-over");
        });
        c.addEventListener("keydown", (e) => {
            if (e.target !== c) return;
            if (e.altKey && (e.key === "ArrowLeft" || e.key === "ArrowRight")) {
                e.preventDefault();
                const bi = buckets.findIndex((b) => b.id === it.bucket);
                const next = buckets[bi + (e.key === "ArrowRight" ? 1 : -1)];
                if (next) { refocus = it.id; move(idsFor(it.id), next.id); }
            } else if (e.key === " ") {
                e.preventDefault();
                chk.checked = !chk.checked;
                chk.dispatchEvent(new Event("change"));
            } else if (e.key === "Enter") {
                e.preventDefault();
                showMenu(moveBtn, it.id);
            }
        });
        return c;
    }

    let refocus = null;
    const countEls = new Map();

    function paintCounts() {
        for (const b of buckets) {
            const n = items.filter((it) => it.bucket === b.id).length;
            const sel = items.filter((it) => it.bucket === b.id && selected.has(it.id)).length;
            const ce = countEls.get(b.id);
            if (ce) ce.textContent = n + "장" + (sel ? " · " + sel + "장 고름" : "");
        }
    }

    function paint() {
        closeMenu();
        clear(grid);
        countEls.clear();
        for (const id of Array.from(selected)) if (!items.some((it) => it.id === id)) selected.delete(id);
        for (const b of buckets) {
            const list = h("ul", { class: "ui-bucket-list", "aria-label": b.title + " 칸의 이미지" });
            for (const it of items) if (it.bucket === b.id) list.appendChild(card(it));
            const count = h("span", { class: "ui-bucket-count" });
            countEls.set(b.id, count);
            const tools = h("span", { class: "ui-bucket-tools" });
            if (!b.fixed && o.onRename) {
                const rb = h("button", { type: "button", class: "ui-btn ui-btn--icon ui-btn--ghost ui-btn--small", "aria-label": "'" + b.title + "' 이름 바꾸기", title: "이름 바꾸기" }, icon("edit"));
                rb.addEventListener("click", () => o.onRename(b.id));
                tools.appendChild(rb);
            }
            if (!b.fixed && o.onRemove) {
                const xb = h("button", { type: "button", class: "ui-btn ui-btn--icon ui-btn--ghost ui-btn--small", "aria-label": "'" + b.title + "' 칸 지우기", title: "칸 지우기(안의 이미지는 '아직 안 묶음'으로)" }, icon("trash"));
                xb.addEventListener("click", () => o.onRemove(b.id));
                tools.appendChild(xb);
            }
            const empty = h("p", { class: "ui-bucket-empty", text: "여기로 이미지 카드를 끌어 놓으세요." });
            const col = h("section", { class: ["ui-bucket", b.fixed && "ui-bucket--fixed"], dataset: { bucket: b.id }, "aria-label": b.title },
                h("header", { class: "ui-bucket-head" },
                    h("h3", { class: "ui-bucket-title", text: b.title }), count, tools),
                b.note ? h("p", { class: "ui-bucket-note", text: b.note }) : null,
                list, list.children.length ? null : empty);
            col.addEventListener("dragover", (e) => {
                if (!Array.from(e.dataTransfer.types || []).includes(DRAG_TYPE)) return;
                e.preventDefault();
                e.dataTransfer.dropEffect = "move";
                col.classList.add("is-over");
            });
            col.addEventListener("dragleave", (e) => { if (!col.contains(e.relatedTarget)) col.classList.remove("is-over"); });
            col.addEventListener("drop", (e) => {
                const data = e.dataTransfer.getData(DRAG_TYPE);
                if (!data) return;
                e.preventDefault();
                e.stopPropagation();
                col.classList.remove("is-over");
                let ids = [];
                try { ids = JSON.parse(data); } catch (err) { ids = []; }
                if (Array.isArray(ids)) move(ids.map(String), b.id);
            });
            grid.appendChild(col);
        }
        if (o.onAdd) {
            const add = h("button", { type: "button", class: "ui-bucket-add" }, icon("plus"), h("span", { text: o.addLabel || "조건 칸 더하기" }));
            add.addEventListener("click", () => o.onAdd());
            grid.appendChild(add);
        }
        paintCounts();
        if (refocus) {
            const n = grid.querySelector(".ui-card[data-id='" + cssEscape(refocus) + "']");
            if (n) n.focus();
            refocus = null;
        }
    }

    paint();
    return {
        el,
        update(nextBuckets, nextItems) {
            if (nextBuckets) buckets = nextBuckets;
            if (nextItems) items = nextItems;
            paint();
        },
        selected: () => Array.from(selected),
        clearSelection() { selected.clear(); paint(); }
    };
}

function cssEscape(s) {
    return window.CSS && CSS.escape ? CSS.escape(s) : String(s).replace(/["'\\]/g, "\\$&");
}
