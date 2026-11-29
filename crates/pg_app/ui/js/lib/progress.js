// 진행 막대. 값을 모를 때는 "진행 중" 줄무늬로 보인다.
//
// const p = progressBar({ label: "분석", max: 12 });  p.set(5, "12장 중 5장 분석 끝");  p.indeterminate("준비 중");

import { h } from "./dom.js";

/**
 * @param {object} [o] { label: 이름표(화면 낭독기·보이는 글자), max: 100, value, text, size: "small" }
 */
export function progressBar(o) {
    const opt = o || {};
    let max = opt.max > 0 ? opt.max : 100;
    const fill = h("div", { class: "ui-progress-fill" });
    const bar = h("div", {
        class: "ui-progress-bar", role: "progressbar", "aria-label": opt.label || "진행", "aria-valuemin": "0"
    }, fill);
    const text = h("span", { class: "ui-progress-text" });
    const el = h("div", { class: ["ui-progress", opt.size && "ui-progress--" + opt.size, opt.class] }, bar, text);

    function set(value, label) {
        el.classList.remove("is-indeterminate");
        const v = Math.max(0, Math.min(Number(value) || 0, max));
        bar.setAttribute("aria-valuemax", String(max));
        bar.setAttribute("aria-valuenow", String(v));
        fill.style.width = (max ? (v / max) * 100 : 0) + "%";
        el.classList.toggle("is-complete", max > 0 && v >= max);
        const t = label !== undefined ? label : Math.round((v / max) * 100) + "%";
        text.textContent = t;
        bar.setAttribute("aria-valuetext", t);
    }
    function indeterminate(label) {
        el.classList.add("is-indeterminate");
        el.classList.remove("is-complete");
        bar.removeAttribute("aria-valuenow");
        bar.removeAttribute("aria-valuemax");
        fill.style.width = "";
        text.textContent = label || "진행 중";
        bar.setAttribute("aria-valuetext", text.textContent);
    }
    if (opt.value === undefined || opt.value === null) indeterminate(opt.text);
    else set(opt.value, opt.text);
    return {
        el, set, indeterminate,
        setMax(m) { if (m > 0) max = m; }
    };
}
