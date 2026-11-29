// 아이콘: 24x24 선 그림(SVG). 외부 그림 파일이나 글꼴을 쓰지 않는다.
// 색은 글자색(currentColor)을 따른다. 아이콘만으로 뜻을 전하지 않는다: 늘 글자와 함께 쓴다.

import { s } from "./dom.js";

// 이름 -> SVG 조각 목록. ["p", d]는 path, ["c", cx, cy, r]는 원, ["r", x, y, w, h]는 사각형.
const ICONS = {
    check: [["p", "M5 12.5l4.5 4.5L19 7.5"]],
    warn: [["p", "M12 3.8L2.8 20h18.4z"], ["p", "M12 10v4.6"], ["p", "M12 17.4v.2"]],
    error: [["c", 12, 12, 9], ["p", "M8.8 8.8l6.4 6.4M15.2 8.8l-6.4 6.4"]],
    info: [["c", 12, 12, 9], ["p", "M12 11v6"], ["p", "M12 7.4v.2"]],
    close: [["p", "M6 6l12 12M18 6L6 18"]],
    plus: [["p", "M12 5v14M5 12h14"]],
    minus: [["p", "M5 12h14"]],
    fit: [["p", "M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5"]],
    actual: [["r", 4, 4, 16, 16], ["p", "M9 9.5l2-1.5v8M14 9.5l2-1.5v8"]],
    help: [["c", 12, 12, 9], ["p", "M9.6 9.4a2.5 2.5 0 1 1 3.6 2.3c-.7.3-1.2.9-1.2 1.6v.6"], ["p", "M12 16.8v.2"]],
    upload: [["p", "M12 16V4.5M7 9l5-5 5 5M4.5 19.5h15"]],
    folder: [["p", "M3 6.5h6l2 2h10v10.5H3z"]],
    file: [["p", "M6.5 3h7.5l4 4v14h-11.5z"], ["p", "M14 3v4h4"]],
    eye: [["p", "M2.5 12s3.5-6.5 9.5-6.5S21.5 12 21.5 12s-3.5 6.5-9.5 6.5S2.5 12 2.5 12z"], ["c", 12, 12, 3]],
    eyeOff: [["p", "M2.5 12s3.5-6.5 9.5-6.5S21.5 12 21.5 12s-3.5 6.5-9.5 6.5S2.5 12 2.5 12z"], ["p", "M4 4l16 16"]],
    lock: [["r", 5.5, 10.5, 13, 9.5], ["p", "M8.5 10.5V8a3.5 3.5 0 0 1 7 0v2.5"]],
    edit: [["p", "M4 20h4.2L19 9.2 14.8 5 4 15.8z"], ["p", "M13 6.8l4.2 4.2"]],
    ban: [["c", 12, 12, 9], ["p", "M5.7 5.7l12.6 12.6"]],
    ruler: [["p", "M3 15.5L15.5 3l5.5 5.5L8.5 21z"], ["p", "M7.2 11.3l2 2M10.3 8.2l2 2M13.4 5.1l2 2"]],
    bond: [["r", 4, 3.5, 16, 6.5], ["r", 4, 14, 16, 6.5], ["p", "M1.5 12h21"]],
    outline: [["p", "M5 5l14 2-2 12-12-2z"]],
    type: [["r", 4, 4, 7, 7], ["r", 13, 13, 7, 7], ["p", "M15 7.5h3M7.5 15v3"]],
    scale: [["c", 10.5, 10.5, 6], ["p", "M15 15l5 5"], ["p", "M8 10.5h5"]],
    undo: [["p", "M9 14L4 9l5-5"], ["p", "M4 9h10a6 6 0 0 1 0 12h-3"]],
    redo: [["p", "M15 14l5-5-5-5"], ["p", "M20 9H10a6 6 0 0 0 0 12h3"]],
    grip: [["c", 9, 6, 1.2], ["c", 15, 6, 1.2], ["c", 9, 12, 1.2], ["c", 15, 12, 1.2], ["c", 9, 18, 1.2], ["c", 15, 18, 1.2]],
    chevronDown: [["p", "M6 9l6 6 6-6"]],
    chevronRight: [["p", "M9 6l6 6-6 6"]],
    chevronLeft: [["p", "M15 6l-6 6 6 6"]],
    arrowRight: [["p", "M4 12h15M13 6l6 6-6 6"]],
    power: [["p", "M12 3v8.5"], ["p", "M6.4 6.6a8 8 0 1 0 11.2 0"]],
    layers: [["p", "M12 3.5l9 5-9 5-9-5z"], ["p", "M3 13.5l9 5 9-5"]],
    move: [["p", "M12 3v18M3 12h18M12 3l-3 3M12 3l3 3M12 21l-3-3M12 21l3-3M3 12l3-3M3 12l3 3M21 12l-3-3M21 12l-3 3"]],
    target: [["c", 12, 12, 8], ["c", 12, 12, 2.5], ["p", "M12 1.5v4M12 18.5v4M1.5 12h4M18.5 12h4"]],
    clock: [["c", 12, 12, 9], ["p", "M12 7v5.5l3.5 2"]],
    spinner: [["p", "M12 3a9 9 0 1 1-9 9"]],
    trash: [["p", "M4 7h16M9.5 7V4.5h5V7M6.5 7l1 13h9l1-13"]],
    download: [["p", "M12 4v11.5M7 11l5 5 5-5M4.5 19.5h15"]],
    settings: [["c", 12, 12, 3], ["p", "M12 2.5v3M12 18.5v3M2.5 12h3M18.5 12h3M5.3 5.3l2.1 2.1M16.6 16.6l2.1 2.1M5.3 18.7l2.1-2.1M16.6 7.4l2.1-2.1"]],
    list: [["p", "M8 6h12M8 12h12M8 18h12"], ["c", 4, 6, 1], ["c", 4, 12, 1], ["c", 4, 18, 1]],
    count: [["p", "M3 12h18"], ["p", "M7 8v8M12 8v8M17 8v8"]]
};

/**
 * 아이콘 요소. 꾸밈용이라 화면 낭독기에는 숨긴다(aria-hidden). 뜻은 옆 글자로 전한다.
 * @param {string} name ICONS의 이름
 * @param {string} [cls] 더할 class
 */
export function icon(name, cls) {
    const parts = ICONS[name] || ICONS.info;
    const svg = s("svg", {
        class: ["ui-icon", cls],
        viewBox: "0 0 24 24",
        width: "24",
        height: "24",
        "aria-hidden": "true",
        focusable: "false",
        fill: "none",
        stroke: "currentColor",
        "stroke-width": "2",
        "stroke-linecap": "round",
        "stroke-linejoin": "round"
    });
    for (const p of parts) {
        if (p[0] === "p") svg.appendChild(s("path", { d: p[1] }));
        else if (p[0] === "c") svg.appendChild(s("circle", { cx: p[1], cy: p[2], r: p[3] }));
        else if (p[0] === "r") svg.appendChild(s("rect", { x: p[1], y: p[2], width: p[3], height: p[4], rx: 1 }));
    }
    return svg;
}

/** 쓸 수 있는 아이콘 이름 목록(시연 페이지용). */
export function iconNames() {
    return Object.keys(ICONS);
}
