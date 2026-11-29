// 표: 머리 칸을 눌러 정렬, 숫자 칸은 오른쪽 정렬(자릿수 맞춤 글꼴).
//
// const t = dataTable({
//   caption: "이미지 목록",
//   columns: [
//     { key: "no", label: "번호", numeric: true },
//     { key: "name", label: "파일 이름" },                       // 글자는 textContent로만 넣는다
//     { key: "flags", label: "표시", sortable: false, render: (row) => chipRow(...) },
//     { key: "mean", label: "평균 절편 (nm)", numeric: true, format: (v) => v.toFixed(1) }
//   ],
//   rows, rowKey: (r) => r.id, sort: { key: "no", dir: "asc" }, onRowClick(row) {}, selectedKey
// });
// t.setRows(newRows);
//
// 정렬은 안정 정렬이다(값이 같으면 원래 순서를 지킨다). 빈 값(null)은 늘 맨 뒤.

import { h, clear } from "./dom.js";
import { icon } from "./icons.js";
import { helpTip } from "./controls.js";

const collator = new Intl.Collator("ko", { numeric: true, sensitivity: "base" });

/**
 * @param {object} o
 * @param {Array<{key: string, label: string, help?: string, numeric?: boolean, sortable?: boolean, format?: Function, render?: Function, sortValue?: Function, width?: "narrow"|"wide"}>} o.columns
 * @param {Array<object>} o.rows
 * @param {string} [o.caption] 표 제목(화면 낭독기·보이는 제목)
 * @param {boolean} [o.captionHidden] 제목을 화면에서 숨길지
 * @param {(row) => string} [o.rowKey]
 * @param {{key: string, dir: "asc"|"desc"}} [o.sort]
 * @param {(row) => void} [o.onRowClick] 있으면 줄을 눌러(또는 Enter) 고를 수 있다
 * @param {string} [o.selectedKey]
 * @param {string|Node} [o.empty] 줄이 없을 때 보일 글
 * @param {boolean} [o.compact]
 */
export function dataTable(o) {
    let rows = o.rows || [];
    let sort = o.sort ? Object.assign({}, o.sort) : null;
    let selectedKey = o.selectedKey === undefined ? null : o.selectedKey;
    const rowKey = o.rowKey || ((r, i) => String(i));

    const table = h("table", { class: ["ui-table", o.compact && "ui-table--compact", o.onRowClick && "ui-table--clickable"] });
    if (o.caption) table.appendChild(h("caption", { class: o.captionHidden ? "u-sr-only" : "ui-table-caption", text: o.caption }));
    const thead = h("thead");
    const headRow = h("tr");
    thead.appendChild(headRow);
    const tbody = h("tbody");
    table.append(thead, tbody);
    const el = h("div", { class: ["ui-table-wrap", o.class] }, table);

    function paintHead() {
        clear(headRow);
        for (const c of o.columns) {
            const th = h("th", { scope: "col", class: [c.numeric && "is-num", c.width && "is-" + c.width] });
            const sortable = c.sortable !== false && !!(c.key);
            if (sortable) {
                const active = sort && sort.key === c.key;
                th.setAttribute("aria-sort", active ? (sort.dir === "asc" ? "ascending" : "descending") : "none");
                const b = h("button", { type: "button", class: "ui-table-sort" },
                    h("span", { text: c.label }),
                    h("span", { class: "ui-table-sort-mark", "aria-hidden": "true", text: active ? (sort.dir === "asc" ? "▲" : "▼") : "↕" }));
                b.addEventListener("click", () => {
                    if (sort && sort.key === c.key) sort.dir = sort.dir === "asc" ? "desc" : "asc";
                    else sort = { key: c.key, dir: "asc" };
                    paintHead();
                    paintBody();
                    if (o.onSort) o.onSort(Object.assign({}, sort));
                });
                th.appendChild(b);
            } else {
                th.textContent = c.label;
            }
            // help: 머리 칸 옆 "?" 도움말 풍선(낱말 뜻·판단 기준).
            if (c.help) {
                th.classList.add("has-help");
                th.title = c.help;
                th.appendChild(helpTip(c.help, c.label));
            }
            headRow.appendChild(th);
        }
    }

    function sortedRows() {
        const list = rows.map((r, i) => ({ r, i }));
        if (!sort) return list;
        const col = o.columns.find((c) => c.key === sort.key);
        if (!col) return list;
        const val = col.sortValue || ((r) => r[col.key]);
        const sign = sort.dir === "desc" ? -1 : 1;
        list.sort((a, b) => {
            const va = val(a.r);
            const vb = val(b.r);
            const na = va === null || va === undefined || (typeof va === "number" && !Number.isFinite(va));
            const nb = vb === null || vb === undefined || (typeof vb === "number" && !Number.isFinite(vb));
            if (na && nb) return a.i - b.i;
            if (na) return 1;
            if (nb) return -1;
            let c = 0;
            if (typeof va === "number" && typeof vb === "number") c = va - vb;
            else c = collator.compare(String(va), String(vb));
            return c !== 0 ? c * sign : a.i - b.i;
        });
        return list;
    }

    function cell(c, r) {
        if (c.render) return c.render(r);
        const v = r[c.key];
        if (v === null || v === undefined || v === "") return "—";
        return c.format ? c.format(v, r) : String(v);
    }

    function paintBody() {
        clear(tbody);
        const list = sortedRows();
        if (!list.length) {
            tbody.appendChild(h("tr", { class: "ui-table-empty" }, h("td", { colspan: String(o.columns.length) }, o.empty || "보일 줄이 없습니다.")));
            return;
        }
        for (const { r, i } of list) {
            const key = rowKey(r, i);
            const tr = h("tr", { dataset: { key }, class: key === selectedKey && "is-selected", "aria-selected": o.onRowClick ? String(key === selectedKey) : null });
            o.columns.forEach((c, ci) => {
                const td = h(ci === 0 && o.rowHeader ? "th" : "td", { class: [c.numeric && "is-num", c.width && "is-" + c.width], scope: ci === 0 && o.rowHeader ? "row" : null });
                const content = cell(c, r);
                if (typeof content === "string" || typeof content === "number") td.textContent = String(content);
                else if (content) td.appendChild(content);
                tr.appendChild(td);
            });
            if (o.onRowClick) {
                tr.tabIndex = 0;
                tr.addEventListener("click", (e) => {
                    if (e.target.closest("button, a, input, select, textarea")) return;
                    choose(key, r);
                });
                tr.addEventListener("keydown", (e) => {
                    if ((e.key === "Enter" || e.key === " ") && e.target === tr) {
                        e.preventDefault();
                        choose(key, r);
                    }
                });
            }
            tbody.appendChild(tr);
        }
    }

    function choose(key, r) {
        selectedKey = key;
        for (const tr of tbody.children) {
            const on = tr.dataset.key === key;
            tr.classList.toggle("is-selected", on);
            tr.setAttribute("aria-selected", String(on));
        }
        o.onRowClick(r);
    }

    paintHead();
    paintBody();
    return {
        el,
        setRows(next) { rows = next || []; paintBody(); },
        setSort(next) { sort = next ? Object.assign({}, next) : null; paintHead(); paintBody(); },
        setSelected(key) { selectedKey = key; paintBody(); },
        sort: () => (sort ? Object.assign({}, sort) : null)
    };
}

// 표 머리에 아이콘을 쓰고 싶을 때 쓸 수 있게 다시 내보낸다.
export { icon };
