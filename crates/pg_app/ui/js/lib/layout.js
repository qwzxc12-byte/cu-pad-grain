// 화면 틀 부품: 화면 머리(제목·한 줄 설명·단추), 구역, 카드, 안내 상자, 두 칸 배치.
// 화면마다 같은 모양을 쓰면 처음 쓰는 사람도 어디를 봐야 할지 바로 안다.

import { h, uid } from "./dom.js";
import { icon } from "./icons.js";

/**
 * 화면 머리.
 * @param {object} o { title, lead: 한두 문장 설명(무엇을 하는 화면이고 다음에 무엇을 누르면 되는지), actions: Node[], steps: ["할 일 1", "할 일 2"] }
 */
export function screenHeader(o) {
    return h("header", { class: "ui-screen-head" },
        h("div", { class: "ui-screen-head-text" },
            h("h2", { class: "ui-screen-title", text: o.title || "" }),
            o.lead ? h("p", { class: "ui-screen-lead", text: o.lead }) : null,
            o.steps && o.steps.length ? h("ol", { class: "ui-howto" }, o.steps.map((t, i) => h("li", {}, h("span", { class: "ui-howto-no", "aria-hidden": "true", text: String(i + 1) }), h("span", { text: t })))) : null
        ),
        o.actions && o.actions.length ? h("div", { class: "ui-screen-actions" }, o.actions) : null
    );
}

/**
 * 구역(카드 모양의 흰 상자).
 * @param {object} o { title, lead, actions: Node[], tone: "plain"|"accent", id }
 * @param {...Node} kids
 */
export function section(o, ...kids) {
    const titleId = o.title ? uid("sec") : null;
    return h("section", { class: ["ui-section", o.tone && "ui-section--" + o.tone, o.class], id: o.id || null, "aria-labelledby": titleId },
        o.title || (o.actions && o.actions.length) ? h("div", { class: "ui-section-head" },
            o.title ? h("h3", { class: "ui-section-title", id: titleId, text: o.title }) : null,
            o.actions && o.actions.length ? h("div", { class: "ui-section-actions" }, o.actions) : null) : null,
        o.lead ? h("p", { class: "ui-section-lead", text: o.lead }) : null,
        kids
    );
}

/**
 * 안내 상자. 종류마다 아이콘과 머리 글자가 달라 색에만 기대지 않는다.
 * @param {object} o { tone: "info"|"warn"|"error"|"ok", title, body: 문자열·Node·배열, actions: Node[] }
 */
export function notice(o) {
    const tone = o.tone || "info";
    const ic = { info: "info", warn: "warn", error: "error", ok: "check" }[tone] || "info";
    const body = o.body === undefined || o.body === null ? [] : Array.isArray(o.body) ? o.body : [o.body];
    return h("div", { class: ["ui-notice", "ui-notice--" + tone, o.class], role: tone === "error" ? "alert" : null },
        icon(ic, "ui-notice-icon"),
        h("div", { class: "ui-notice-body" },
            o.title ? h("p", { class: "ui-notice-title", text: o.title }) : null,
            body.map((b) => (typeof b === "string" ? h("p", { text: b }) : b)),
            o.actions && o.actions.length ? h("div", { class: "ui-notice-actions" }, o.actions) : null)
    );
}

/** 두 칸 배치(왼쪽 목록·오른쪽 보기 등). 좁은 창에서는 위아래로 쌓인다. side = "left"(왼쪽이 좁은 칸) | "right" */
export function split(main, side, o) {
    const opt = o || {};
    return h("div", { class: ["ui-split", opt.side === "right" ? "ui-split--side-right" : "ui-split--side-left", opt.class] },
        opt.side === "right" ? [h("div", { class: "ui-split-main" }, main), h("div", { class: "ui-split-side" }, side)]
            : [h("div", { class: "ui-split-side" }, side), h("div", { class: "ui-split-main" }, main)]);
}

/** 가로 줄(단추 모음 등). */
export function row(...kids) {
    return h("div", { class: "u-row" }, kids);
}

/** 정의 목록(이름: 값). items = [[이름, 값(문자열·Node)], ...]. 값은 textContent로 들어간다. */
export function facts(items) {
    return h("dl", { class: "ui-facts" }, items.map(([k, v]) => [h("dt", { text: k }), h("dd", {}, v === null || v === undefined || v === "" ? "—" : v)]));
}
