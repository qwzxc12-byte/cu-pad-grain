// DOM 도우미. 모든 화면과 부품이 이 함수로 요소를 만든다.
//
// 지킬 것
// - 파일에서 온 문자열(파일 이름, 장비 정보, 조건 이름)은 text 속성이나 자식 문자열로만 넣는다.
//   이 모듈은 innerHTML을 쓰지 않으며, 화면 모듈도 innerHTML을 쓰지 않는다.
// - CSP(style-src 'self') 때문에 style="..." 속성은 쓰지 않는다. 동적 스타일은 style 객체(CSSOM)나 class로 준다.

const SVG_NS = "http://www.w3.org/2000/svg";

// 속성 이름 그대로 요소의 property로 넣는 것들. 나머지는 setAttribute로 넣는다.
const PROPS = new Set([
    "value", "checked", "disabled", "hidden", "id", "name", "type", "title", "placeholder",
    "htmlFor", "tabIndex", "open", "autocomplete", "min", "max", "step", "multiple", "accept",
    "selected", "readOnly", "required", "rows", "draggable", "spellcheck", "inputMode"
]);

/**
 * 요소를 만든다.
 *
 * h("button", { class: "ui-btn", text: "열기", on: { click: fn } })
 * h("div", { class: ["a", cond && "b"], dataset: { id: "3" }, style: { width: "20px" } }, child1, "글자", [child2])
 *
 * props
 * - class: 문자열 또는 배열(거짓 값은 빠진다)
 * - text: textContent로 넣는다
 * - on: { 이벤트: 함수 }
 * - dataset: { 이름: 값 }
 * - style: { 속성: 값 } (CSSOM으로 넣는다. "--변수"도 된다)
 * - aria-*, role, data-* 같은 나머지: setAttribute (true는 빈 값, false·null·undefined는 넣지 않음)
 */
export function h(tag, props, ...kids) {
    const el = document.createElement(tag);
    applyProps(el, props, false);
    append(el, kids);
    return el;
}

/** SVG 요소를 만든다. props는 h와 같고, 나머지 속성은 모두 setAttribute로 넣는다. */
export function s(tag, props, ...kids) {
    const el = document.createElementNS(SVG_NS, tag);
    applyProps(el, props, true);
    append(el, kids);
    return el;
}

function applyProps(el, props, isSvg) {
    if (!props) return;
    for (const key of Object.keys(props)) {
        const v = props[key];
        if (v === undefined || v === null || v === false) continue;
        if (key === "class") {
            const cls = Array.isArray(v) ? v.filter(Boolean).join(" ") : String(v);
            if (cls) el.setAttribute("class", cls);
        } else if (key === "text") {
            el.textContent = String(v);
        } else if (key === "on") {
            for (const type of Object.keys(v)) if (typeof v[type] === "function") el.addEventListener(type, v[type]);
        } else if (key === "dataset") {
            for (const k of Object.keys(v)) if (v[k] !== undefined && v[k] !== null) el.dataset[k] = String(v[k]);
        } else if (key === "style") {
            setStyle(el, v);
        } else if (!isSvg && PROPS.has(key)) {
            el[key] = v;
        } else {
            el.setAttribute(key, v === true ? "" : String(v));
        }
    }
}

/** 자식을 붙인다. 문자열·숫자는 글자 노드로, 배열은 펼쳐서, 거짓 값은 건너뛴다. */
export function append(parent, kids) {
    if (kids === undefined || kids === null || kids === false) return parent;
    if (!Array.isArray(kids)) kids = [kids];
    for (const k of kids) {
        if (k === undefined || k === null || k === false) continue;
        if (Array.isArray(k)) append(parent, k);
        else if (typeof k === "string" || typeof k === "number") parent.appendChild(document.createTextNode(String(k)));
        else parent.appendChild(k);
    }
    return parent;
}

/** 자식을 모두 지운다. */
export function clear(el) {
    while (el.firstChild) el.removeChild(el.firstChild);
    return el;
}

/** 자식을 모두 바꾼다. */
export function replaceKids(el, ...kids) {
    clear(el);
    append(el, kids);
    return el;
}

/** CSSOM으로 스타일을 넣는다(CSP가 허용한다). 값이 null이면 지운다. */
export function setStyle(el, obj) {
    for (const k of Object.keys(obj)) {
        const v = obj[k];
        if (k.startsWith("--")) {
            if (v === null || v === undefined) el.style.removeProperty(k);
            else el.style.setProperty(k, String(v));
        } else {
            el.style[k] = v === null || v === undefined ? "" : String(v);
        }
    }
    return el;
}

/** 이벤트를 걸고, 떼는 함수를 돌려준다. */
export function on(target, type, fn, opts) {
    target.addEventListener(type, fn, opts);
    return () => target.removeEventListener(type, fn, opts);
}

let uidCounter = 0;
/** 이 화면 안에서 겹치지 않는 id. aria-describedby 등에 쓴다. */
export function uid(prefix) {
    uidCounter += 1;
    return (prefix || "ui") + "-" + uidCounter;
}

/** 화면 낭독기에만 들리는 글자. */
export function srOnly(text) {
    return h("span", { class: "u-sr-only", text });
}

/** 요소 안에서 키보드로 갈 수 있는 요소 목록. */
export function focusables(root) {
    const sel = "a[href], button:not([disabled]), input:not([disabled]):not([type=hidden]), select:not([disabled]), textarea:not([disabled]), summary, [tabindex]:not([tabindex='-1'])";
    return Array.from(root.querySelectorAll(sel)).filter((el) => !el.closest("[hidden]") && el.getClientRects().length > 0);
}

/** 값을 [lo, hi]로 자른다. */
export function clamp(v, lo, hi) {
    return v < lo ? lo : v > hi ? hi : v;
}
