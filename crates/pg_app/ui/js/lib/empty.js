// 빈 상태 안내: 보여 줄 것이 없을 때 "왜 비었는지"와 "무엇을 하면 되는지"를 함께 보인다.
//
// emptyState({ icon: "upload", title: "아직 올린 이미지가 없습니다", body: "TIFF 파일이나 조건 폴더를 끌어 놓으세요.", actions: [button(...)] })

import { h } from "./dom.js";
import { icon } from "./icons.js";

/**
 * @param {object} o { icon, title, body(문자열·Node·배열), actions(Node 배열), tone: "plain"|"busy"|"error", compact }
 */
export function emptyState(o) {
    const body = o.body === undefined || o.body === null ? null
        : Array.isArray(o.body) ? o.body.map((b) => (typeof b === "string" ? h("p", { text: b }) : b))
            : typeof o.body === "string" ? h("p", { text: o.body }) : o.body;
    return h("div", { class: ["ui-empty", o.tone && "ui-empty--" + o.tone, o.compact && "ui-empty--compact", o.class], role: o.tone === "error" ? "alert" : null },
        h("div", { class: "ui-empty-icon" }, icon(o.icon || "info")),
        h("h2", { class: "ui-empty-title", text: o.title || "" }),
        body ? h("div", { class: "ui-empty-body" }, body) : null,
        o.actions && o.actions.length ? h("div", { class: "ui-empty-actions" }, o.actions) : null
    );
}
