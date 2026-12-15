// 이미지 보기 부품: 회색 영상 + 겹침 영상(경계 등) + 벡터 겹침(pad 윤곽, 접합선, 시험선, 표식).
//
// 좌표 약속
// - 주고받는 좌표는 모두 "원본 화소" 좌표(실수)다. 화소 (x, y)는 [x, x+1) x [y, y+1)이고 중심은 (x+0.5, y+0.5)다
//   (pg_pipeline·pg_pad와 같다). 서버가 줄인 영상을 주면 setBase(src, { ratio })로
//   "영상 화소 = 원본 화소 x ratio"를 알려 준다. 겹침 영상도 저마다 ratio를 줄 수 있다.
// - 접합선은 pg_img::LineY와 같은 꼴 { y0, slope } (y = y0 + slope * x)로 주고받는다.
// - 시험선은 pg_measure::TestLine과 같은 꼴 { dir: "h"|"v", pos } (가로선은 y = pos + 0.5, 세로선은 x = pos + 0.5)이고,
//   Cu 구간 runs는 선을 따라 잰 [시작, 끝] 좌표(원본 화소) 목록이다.
//
// 그리기
// - 영상은 CSS transform으로 옮기고 키운다(큰 영상도 부드럽다). 확대해 영상 화소 하나가 화면 2픽셀 이상이면
//   image-rendering: pixelated로 화소를 또렷하게 보인다.
// - 벡터는 화면 좌표의 SVG로 따로 그린다(선 굵기·손잡이 크기가 확대와 상관없이 같다). 색·선 모양은 base.css의 .v-* 규칙.
//
// 키보드(보기 칸에 초점이 있을 때. 화면 낭독기용 설명은 보기 칸의 aria-describedby에도 있다)
// - + / - : 확대·축소, 0 : pad에 맞춤(윤곽이 없으면 영상 전체), 9 : 영상 전체, 1 : 100%, 화살표 : 화면 옮기기(Shift는 크게)
// - 스페이스를 누르고 있는 동안 겹침을 숨긴다(원본과 비교)
// - Ctrl+Z 되돌리기, Ctrl+Y(또는 Ctrl+Shift+Z) 다시 하기
// - Tab으로 꼭짓점·접합선·표식 손잡이로 옮겨 가서 화살표(1픽셀, Shift는 10픽셀)로 옮긴다. Delete로 지운다.
// - 수동 세기: N(또는 PageDown) 다음 구간, P(또는 PageUp) 앞 구간. 세는 선에 초점을 두고 화살표로 표시를 옮겨 Enter로 표식을 찍는다.
// - 다각형 그리기(startPolygonDraw): 화살표로 십자 표시를 옮기고(Shift는 10픽셀) Space로 점 찍기, Enter로 닫기,
//   Backspace(또는 Ctrl+Z)로 마지막 점 지우기, Esc로 취소.
//
// 마우스
// - 윤곽 고치기: 꼭짓점 끌기, 변 가운데 ＋ 손잡이를 누르면 꼭짓점 넣기(누른 채 끌면 넣은 꼭짓점을 바로 옮김),
//   꼭짓점 오른쪽 클릭으로 지우기. 변을 두 번 눌러도 그 자리에 꼭짓점이 들어간다.
// - 'Cu 내부를 자른 변' 고르기(setCutPick(true)): 변을 누르면 표시하고 다시 누르면 푼다. 키보드는 꼭짓점에서 C(다음 변).
//   표시는 변에 붙어 다닌다: 꼭짓점을 옮기면 그대로, 변에 꼭짓점을 넣으면 나뉜 두 변이 물려받고,
//   꼭짓점을 지우면 합쳐진 두 변이 모두 표시돼 있을 때만 남는다. 다시 그리면 모두 풀린다.
// - 다각형 그리기: 누를 때마다 점, 끌면 화면 옮기기, 첫 점 누르기나 두 번 누르기로 닫기.

import { h, s, clear, clamp, uid } from "./dom.js";
import { icon } from "./icons.js";
import { toast } from "./toast.js";

const HIT_LINE_PX = 10; // 선을 눌렀다고 보는 화면 거리
const CLICK_SLOP_PX = 4; // 이만큼 안 움직였으면 누름(끌기 아님)
// 접합선 상태 이름. 서버의 접합선 출처(auto·candidate·confirmed·manual)와 같고, guide는 선을 못 찾았을 때의 안내 점선이다.
const BOND_LABELS = {
    auto: "자동", candidate: "후보(확인 안 함)", confirmed: "자동 후보 확인", manual: "직접 위치 수정", guide: "없음(끌어 놓으면 직접 지정)"
};
const DBL_MS = 450; // 두 번 누름 간격
const HISTORY_MAX = 30;
const COUNT_END_GAP = 1; // 세기: Cu 구간 끝(옆벽·접합선·pad 끝·테두리)에서 이만큼(원본 화소) 안은 표식을 받지 않는다
const CLOSE_PX = 10; // 그리기: 첫 점에서 이 화면 거리 안이면 닫기
const MID_MIN_EDGE_PX = 30; // 변이 화면에서 이보다 짧으면 가운데 ＋ 손잡이를 숨긴다(꼭짓점과 겹침)
const DRAW_MAX_POINTS = 10000; // 서버가 받는 꼭짓점 수 상한
const DRAW_MIN_AREA = 4; // 그리기: 이보다 좁은(원본 화소²) 다각형은 닫지 않는다

/**
 * 보기 부품을 만든다.
 * @param {HTMLElement} host 넣을 곳
 * @param {object} [opts]
 * @param {number} [opts.sourceWidth] 원본 화소 너비(모르면 바탕 영상에서 얻는다)
 * @param {number} [opts.sourceHeight]
 * @param {string} [opts.label] 보기 칸 이름(화면 낭독기)
 * @param {boolean} [opts.toolbar=true] 확대·축소 도구 줄을 보일지
 * @param {boolean} [opts.baseOnly=false] 겹침 없는 분석 입력을 보여 주는 창
 * @param {{x:number,y:number}[]} [opts.fitPoints] 윤곽을 그리지 않고 맞춤에만 쓰는 점
 * @param {boolean} [opts.legend=true] 범례를 보일지
 * @param {Node[]} [opts.tools] 도구 줄 오른쪽에 더할 요소
 * @param {(url: string) => Promise<Blob>} [opts.loadBlob] 문자열 주소를 받는 함수(보통 api.getBlob). 주면 /api/ 주소도 쓸 수 있다
 * @param {number} [opts.maxZoom=32] 최대 배율(원본 화소 1개 = 화면 32픽셀)
 * @param {(view: {z, tx, ty}) => void} [opts.onViewChange]
 * @param {"tall"|"short"|"fill"} [opts.height] 보기 칸 높이(기본: 창 높이의 62%)
 */
export function createViewer(host, opts) {
    const o = Object.assign({ toolbar: true, legend: true, maxZoom: 32, label: "이미지 보기" }, opts);
    const ac = new AbortController();
    const sig = { signal: ac.signal };
    let W = Math.max(0, o.sourceWidth | 0);
    let H = Math.max(0, o.sourceHeight | 0);
    let baseRatio = 1;
    const view = { z: 1, tx: 0, ty: 0 };
    let fitMode = true;
    let fittedToOutline = false; // 이 영상에서 윤곽에 한 번 맞췄는지
    let vw = 0;
    let vh = 0;
    let raf = 0;
    let destroyed = false;
    const ownedUrls = new Set();

    // ── 자료 ──
    const layers = new Map(); // id -> { id, label, img, visible, opacity, kind, ratio, url }
    let outline = null; // { pts, cuts(변마다 참/거짓), auto, editable, onChange, onCommit, onCuts, sel }
    let cutPick = false; // 변을 눌러 'Cu 내부를 자른 변'을 고르는 중
    let bond = null; // { y0, slope, x0, x1, state, editable, onChange, onCommit, onAccept, onRevert, accepting }
    let tests = null; // [{ dir, pos, runs }]
    let count = null; // { dir, pos, runs, marks, editable, onChange, onCommit, cursor, seg, followZoom }
    let markers = null; // [{ x1, y1, x2, y2, label } | { x, y, label }]
    let draw = null; // 다각형 그리기 중: { pts, mouse, kb, src: "mouse"|"kb", onDone, onCancel, lastClick }
    let hist = [];
    let redoStack = [];

    // ── DOM ──
    const keysId = uid("vkeys");
    const statusEl = h("p", { class: "ui-viewer-status", "aria-live": "polite" });
    const posEl = h("span", { class: "ui-viewer-pos", "aria-hidden": "true" });
    const msgEl = h("div", { class: "ui-viewer-msg", hidden: true });
    const badge = h("div", { class: "ui-viewer-badge", "aria-hidden": "true" }, icon("eyeOff"), h("span", { text: "겹침 숨김: 원본 보는 중" }));
    const baseImg = h("img", { class: "ui-viewer-base", alt: "", draggable: false });
    const layerBox = h("div", { class: "ui-viewer-layers" });
    const stage = h("div", { class: "ui-viewer-stage" }, baseImg, layerBox);
    const svg = s("svg", { class: "ui-viewer-svg" });
    const gAuto = s("g", { class: "v-group-auto" });
    const gTests = s("g", { class: "v-group-tests" });
    const gMarkers = s("g", { class: "v-group-markers" });
    const gOutline = s("g", { class: "v-group-outline" });
    const gBond = s("g", { class: "v-group-bond" });
    const gCount = s("g", { class: "v-group-count" });
    const gDraw = s("g", { class: "v-group-draw" });
    svg.append(gAuto, gTests, gMarkers, gOutline, gBond, gCount, gDraw);
    const floatBox = h("div", { class: "ui-viewer-float" });
    const viewport = h("div", {
        class: "ui-viewer-viewport", tabIndex: 0, role: "application",
        "aria-label": o.label, "aria-describedby": keysId, "aria-roledescription": "이미지 보기"
    }, stage, svg, floatBox, msgEl, badge);
    const keysHelp = h("p", {
        class: "u-sr-only", id: keysId,
        text: "더하기와 빼기로 확대 축소, 0은 창에 맞춤, 1은 100%, 화살표로 화면 이동, 스페이스를 누르고 있으면 겹침을 숨깁니다. Tab으로 손잡이로 옮겨 화살표로 1픽셀씩 옮기고 Shift와 함께 10픽셀씩 옮깁니다. Delete로 지우고 Ctrl+Z로 되돌립니다. 윤곽을 그리는 중에는 화살표로 십자 표시를 옮기고 Space로 점을 찍고 Enter로 닫습니다. Backspace는 마지막 점 지우기, Esc는 취소입니다."
    });

    const zoomLabel = h("span", { class: "ui-viewer-zoom", "aria-live": "off" });
    let toolbarEl = null;
    if (o.toolbar) {
        const holdBtn = h("button", { type: "button", class: "ui-btn ui-btn--small ui-viewer-hold", title: "누르고 있는 동안 겹침을 숨깁니다(스페이스도 됩니다)" },
            icon("eye"), h("span", { text: "원본 보기(누르고 있기)" }));
        bindHold(holdBtn);
        toolbarEl = h("div", { class: "ui-viewer-toolbar", role: "toolbar", "aria-label": "이미지 보기 도구" },
            tbtn("minus", "축소 (-)", () => zoomBy(1 / 1.25)),
            zoomLabel,
            tbtn("plus", "확대 (+)", () => zoomBy(1.25)),
            tbtn("fit", "pad에 맞춤 (0)", () => fit(), "맞춤"),
            tbtn("fit", "영상 전체 보기 (9)", () => fitAll(), "전체"),
            tbtn("actual", "100% (1)", () => zoomTo(1), "100%"),
            o.baseOnly ? null : h("span", { class: "ui-viewer-sep", "aria-hidden": "true" }),
            o.baseOnly ? null : holdBtn,
            o.tools && o.tools.length ? h("span", { class: "ui-viewer-tools" }, o.tools) : null
        );
    }
    const legendEl = h("ul", { class: "ui-legend", "aria-label": "범례와 겹침 켜고 끄기" });
    const foot = h("div", { class: "ui-viewer-foot" }, h("div", { class: "ui-viewer-statusline" }, statusEl, posEl), o.legend ? legendEl : null);
    const root = h("div", { class: ["ui-viewer", o.height && "ui-viewer--" + o.height, o.class] }, toolbarEl, viewport, foot, keysHelp);
    host.appendChild(root);

    function tbtn(ic, label, fn, text) {
        const b = h("button", { type: "button", class: ["ui-btn", "ui-btn--small", !text && "ui-btn--icon"], "aria-label": label, title: label },
            icon(ic), text ? h("span", { text }) : null);
        b.addEventListener("click", fn, sig);
        return b;
    }

    function bindHold(btn) {
        const down = () => setOverlaysHidden(true);
        const up = () => setOverlaysHidden(false);
        btn.addEventListener("pointerdown", (e) => { btn.setPointerCapture(e.pointerId); down(); }, sig);
        btn.addEventListener("pointerup", up, sig);
        btn.addEventListener("pointercancel", up, sig);
        btn.addEventListener("lostpointercapture", up, sig);
        btn.addEventListener("keydown", (e) => { if ((e.key === " " || e.key === "Enter") && !e.repeat) { e.preventDefault(); down(); } }, sig);
        btn.addEventListener("keyup", (e) => { if (e.key === " " || e.key === "Enter") up(); }, sig);
        btn.addEventListener("blur", up, sig);
    }

    // ── 보기 변환 ──
    function measure() {
        const r = viewport.getBoundingClientRect();
        vw = r.width;
        vh = r.height;
    }
    function fitZoom() {
        if (!W || !H || !vw || !vh) return 1;
        const m = 16;
        return Math.max(1e-4, Math.min((vw - 2 * m) / W, (vh - 2 * m) / H));
    }
    function minZoom() {
        return Math.min(fitZoom() * 0.5, 1);
    }
    function clampView() {
        if (!W || !H) return;
        const keep = 48;
        view.tx = clamp(view.tx, keep - W * view.z, vw - keep);
        view.ty = clamp(view.ty, keep - H * view.z, vh - keep);
    }
    // pad 윤곽이 있으면 그 둘레(가장자리 여유 15 %, 최소 24화소)를 보기 칸에 맞춘다. 없으면 영상 전체.
    function padBox() {
        const points = outline?.pts || o.fitPoints;
        if (!points || points.length < 3 || !W || !H) return null;
        let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
        for (const p of points) {
            x0 = Math.min(x0, p.x); y0 = Math.min(y0, p.y); x1 = Math.max(x1, p.x); y1 = Math.max(y1, p.y);
        }
        if (!(x1 > x0 && y1 > y0)) return null;
        const mx = Math.max(24, (x1 - x0) * 0.15), my = Math.max(24, (y1 - y0) * 0.15);
        x0 = Math.max(0, x0 - mx); y0 = Math.max(0, y0 - my); x1 = Math.min(W, x1 + mx); y1 = Math.min(H, y1 + my);
        // 영상 거의 전체면 굳이 따로 맞추지 않는다.
        if ((x1 - x0) * (y1 - y0) > 0.8 * W * H) return null;
        return { x0, y0, x1, y1 };
    }
    function fit() {
        measure();
        fitMode = true;
        const b = padBox();
        if (b) {
            const m = 16;
            const z = Math.max(1e-4, Math.min((vw - 2 * m) / (b.x1 - b.x0), (vh - 2 * m) / (b.y1 - b.y0)));
            view.z = clamp(z, minZoom(), o.maxZoom);
            view.tx = vw / 2 - ((b.x0 + b.x1) / 2) * view.z;
            view.ty = vh / 2 - ((b.y0 + b.y1) / 2) * view.z;
        } else {
            view.z = fitZoom();
            view.tx = (vw - W * view.z) / 2;
            view.ty = (vh - H * view.z) / 2;
        }
        schedule();
    }
    /** 영상 전체를 보기 칸에 맞춘다(pad 윤곽과 상관없이). */
    function fitAll() {
        measure();
        fitMode = false;
        view.z = fitZoom();
        view.tx = (vw - W * view.z) / 2;
        view.ty = (vh - H * view.z) / 2;
        schedule();
    }
    function zoomAt(z2, sx, sy) {
        const nz = clamp(z2, minZoom(), o.maxZoom);
        const x = (sx - view.tx) / view.z;
        const y = (sy - view.ty) / view.z;
        view.z = nz;
        view.tx = sx - x * nz;
        view.ty = sy - y * nz;
        fitMode = false;
        clampView();
        schedule();
    }
    function zoomBy(f) {
        measure();
        zoomAt(view.z * f, vw / 2, vh / 2);
    }
    /** 배율 z(원본 화소 1개 = 화면 z픽셀)로. x, y(원본 화소)를 주면 그 점을 가운데에 둔다. */
    function zoomTo(z, x, y) {
        measure();
        if (x === undefined || y === undefined) {
            zoomAt(z, vw / 2, vh / 2);
        } else {
            view.z = clamp(z, minZoom(), o.maxZoom);
            view.tx = vw / 2 - x * view.z;
            view.ty = vh / 2 - y * view.z;
            fitMode = false;
            clampView();
            schedule();
        }
    }
    function centerOn(x, y, z) {
        zoomTo(z === undefined ? view.z : z, x, y);
    }
    function panBy(dx, dy) {
        view.tx += dx;
        view.ty += dy;
        fitMode = false;
        clampView();
        schedule();
    }
    /** 점이 화면 밖(가장자리 40픽셀 안쪽 밖)이면 보이게 옮긴다. */
    function ensureVisible(x, y) {
        const m = 40;
        const sx = SX(x);
        const sy = SY(y);
        let dx = 0;
        let dy = 0;
        if (sx < m) dx = m - sx;
        else if (sx > vw - m) dx = vw - m - sx;
        if (sy < m) dy = m - sy;
        else if (sy > vh - m) dy = vh - m - sy;
        if (dx || dy) panBy(dx, dy);
    }
    const SX = (x) => view.tx + x * view.z;
    const SY = (y) => view.ty + y * view.z;
    function toImage(e) {
        const r = viewport.getBoundingClientRect();
        return { x: (e.clientX - r.left - view.tx) / view.z, y: (e.clientY - r.top - view.ty) / view.z, sx: e.clientX - r.left, sy: e.clientY - r.top };
    }

    function schedule() {
        if (raf || destroyed) return;
        raf = requestAnimationFrame(() => {
            raf = 0;
            place();
        });
    }

    // ── 그리기 ──
    function place() {
        if (destroyed) return;
        stage.style.transform = "translate(" + view.tx + "px," + view.ty + "px) scale(" + view.z + ")";
        root.classList.toggle("is-pixelated", view.z * baseRatio >= 2);
        zoomLabel.textContent = formatZoom(view.z);
        svg.setAttribute("width", String(vw));
        svg.setAttribute("height", String(vh));
        placeAuto();
        placeTests();
        placeMarkers();
        placeOutline();
        placeBond();
        placeCount();
        placeDraw();
        if (o.onViewChange) o.onViewChange({ z: view.z, tx: view.tx, ty: view.ty });
    }

    function polyD(pts, close) {
        if (!pts || !pts.length) return "";
        let d = "M" + r1(SX(pts[0].x)) + " " + r1(SY(pts[0].y));
        for (let i = 1; i < pts.length; i++) d += "L" + r1(SX(pts[i].x)) + " " + r1(SY(pts[i].y));
        return close ? d + "Z" : d;
    }

    // 자동 윤곽(고치기 전): 옅은 점선
    let autoPath = null;
    function buildAuto() {
        clear(gAuto);
        autoPath = null;
        if (outline && outline.auto && outline.auto.length >= 3) {
            autoPath = s("path", { class: "v-auto" });
            gAuto.appendChild(autoPath);
        }
    }
    function placeAuto() {
        if (autoPath) autoPath.setAttribute("d", polyD(outline.auto, true));
    }

    // 시험선(전체, 옅게)
    let testPath = null;
    function buildTests() {
        clear(gTests);
        testPath = null;
        if (tests && tests.length) {
            testPath = s("path", { class: "v-test" });
            gTests.appendChild(testPath);
        }
    }
    function lineSegments(ln) {
        const runs = ln.runs && ln.runs.length ? ln.runs : [[0, ln.dir === "h" ? W : H]];
        const c = ln.pos + 0.5;
        return runs.map((r) => (ln.dir === "h" ? [{ x: r[0], y: c }, { x: r[1], y: c }] : [{ x: c, y: r[0] }, { x: c, y: r[1] }]));
    }
    function placeTests() {
        if (!testPath) return;
        let d = "";
        for (const ln of tests) for (const seg of lineSegments(ln)) d += polyD(seg, false);
        testPath.setAttribute("d", d);
    }

    // 표식(CD 폭을 잰 곳 등)
    function buildMarkers() {
        clear(gMarkers);
        if (!markers) return;
        for (const m of markers) {
            const g = s("g", { class: "v-measure" });
            if (m.x2 !== undefined) {
                g.append(s("line", { class: "v-measure-line-under" }), s("line", { class: "v-measure-line" }));
            } else {
                g.append(s("circle", { class: "v-measure-dot", r: 5 }));
            }
            if (m.label) {
                const t = s("text", { class: "v-measure-text" });
                t.textContent = m.label;
                g.appendChild(t);
            }
            gMarkers.appendChild(g);
        }
    }
    function placeMarkers() {
        if (!markers) return;
        const gs = gMarkers.children;
        markers.forEach((m, i) => {
            const g = gs[i];
            if (!g) return;
            if (m.x2 !== undefined) {
                for (const ln of g.querySelectorAll("line")) {
                    ln.setAttribute("x1", r1(SX(m.x1))); ln.setAttribute("y1", r1(SY(m.y1)));
                    ln.setAttribute("x2", r1(SX(m.x2))); ln.setAttribute("y2", r1(SY(m.y2)));
                }
            } else {
                const c = g.querySelector("circle");
                c.setAttribute("cx", r1(SX(m.x))); c.setAttribute("cy", r1(SY(m.y)));
            }
            const t = g.querySelector("text");
            if (t) {
                const tx = m.x2 !== undefined ? (m.x1 + m.x2) / 2 : m.x;
                const ty = m.x2 !== undefined ? Math.min(m.y1, m.y2) : m.y;
                t.setAttribute("x", r1(SX(tx)));
                t.setAttribute("y", r1(SY(ty) - 10));
            }
        });
    }

    // ── pad 윤곽 ──
    let olUnder = null;
    let olPath = null;
    let olCut = null; // 'Cu 내부를 자른 변'
    let edgeEls = [];
    let midEls = [];
    let vertEls = [];
    function buildOutline(focusIndex) {
        // 다시 그리면 손잡이 요소가 새로 생기므로, 초점이 손잡이에 있었으면 같은 번호로 돌려준다.
        const hadFocus = gOutline.contains(document.activeElement);
        if (focusIndex === undefined && hadFocus && document.activeElement.getAttribute("data-role") === "vertex") focusIndex = Number(document.activeElement.getAttribute("data-i"));
        clear(gOutline);
        edgeEls = [];
        midEls = [];
        vertEls = [];
        olUnder = olPath = olCut = null;
        if (!outline || !outline.pts || outline.pts.length < 2) return;
        olUnder = s("path", { class: "v-outline-under" });
        olPath = s("path", { class: "v-outline" });
        olCut = s("path", { class: "v-cut" });
        gOutline.append(olUnder, olPath, olCut);
        // 다각형을 그리는 동안에는 손잡이를 숨긴다(윤곽은 옅게만 보인다).
        if (!outline.editable || draw) {
            placeOutline();
            if (hadFocus) viewport.focus({ preventScroll: true });
            return;
        }
        const gEdges = s("g", { class: "v-edges" });
        const gMids = s("g", { class: "v-mids" });
        const gVerts = s("g", { class: "v-verts" });
        const n = outline.pts.length;
        for (let i = 0; i < n; i++) {
            const e = s("line", { class: "v-edge", "data-role": "edge", "data-i": String(i) });
            gEdges.appendChild(e);
            edgeEls.push(e);
            // 변 가운데 ＋ 손잡이: 누르면 꼭짓점을 넣는다(키보드는 꼭짓점에서 I).
            const m = s("g", { class: "v-mid", "data-role": "mid", "data-i": String(i), "aria-hidden": "true" },
                s("circle", { class: "v-mid-hit", r: 9 }),
                s("circle", { class: "v-mid-ring", r: 6 }),
                s("circle", { class: "v-mid-body", r: 4.5 }),
                s("path", { class: "v-mid-plus", d: "M-2.2 0H2.2M0 -2.2V2.2" }));
            gMids.appendChild(m);
            midEls.push(m);
        }
        for (let i = 0; i < n; i++) {
            const g = s("g", { class: "v-vert", "data-role": "vertex", "data-i": String(i), tabindex: "0", role: "button" },
                s("circle", { class: "v-vert-hit", r: 12 }),
                s("circle", { class: "v-vert-sel", r: 10.5 }),
                s("circle", { class: "v-vert-ring", r: 7.5 }),
                s("circle", { class: "v-vert-dot", r: 5 }));
            g.addEventListener("focus", () => selectVertex(i, false), sig);
            gVerts.appendChild(g);
            vertEls.push(g);
        }
        gOutline.append(gEdges, gMids, gVerts);
        placeOutline(); // 이름표(aria-label)와 위치를 바로 채운다(다음 그림 차례를 기다리지 않는다)
        if (focusIndex !== undefined && vertEls.length) {
            vertEls[Math.min(focusIndex, vertEls.length - 1)].focus({ preventScroll: true });
        } else if (hadFocus) {
            viewport.focus({ preventScroll: true });
        }
    }
    function placeOutline() {
        if (!olPath) return;
        const pts = outline.pts;
        const d = polyD(pts, true);
        olUnder.setAttribute("d", d);
        olPath.setAttribute("d", d);
        const n = pts.length;
        let cd = "";
        for (let i = 0; i < n; i++) if (outline.cuts[i]) cd += polyD([pts[i], pts[(i + 1) % n]], false);
        olCut.setAttribute("d", cd);
        for (let i = 0; i < edgeEls.length; i++) {
            const a = pts[i];
            const b = pts[(i + 1) % n];
            const e = edgeEls[i];
            e.setAttribute("x1", r1(SX(a.x))); e.setAttribute("y1", r1(SY(a.y)));
            e.setAttribute("x2", r1(SX(b.x))); e.setAttribute("y2", r1(SY(b.y)));
            const m = midEls[i];
            if (m) {
                const ax = SX(a.x), ay = SY(a.y), bx = SX(b.x), by = SY(b.y);
                m.setAttribute("transform", "translate(" + r1((ax + bx) / 2) + " " + r1((ay + by) / 2) + ")");
                m.classList.toggle("is-tight", Math.hypot(bx - ax, by - ay) < MID_MIN_EDGE_PX);
            }
        }
        for (let i = 0; i < vertEls.length; i++) {
            const p = pts[i];
            const g = vertEls[i];
            g.setAttribute("transform", "translate(" + r1(SX(p.x)) + " " + r1(SY(p.y)) + ")");
            g.classList.toggle("is-selected", outline.sel === i);
            g.setAttribute("aria-label", "꼭짓점 " + (i + 1) + "/" + n + ": x " + fmtPx(p.x) + ", y " + fmtPx(p.y) + ". 화살표로 옮기기, Delete로 지우기, I로 다음 변 가운데에 꼭짓점 넣기" + (outline.onCuts ? ", C로 다음 변을 Cu 내부를 자른 변으로 표시(지금 " + (outline.cuts[i] ? "표시함" : "표시 안 함") + ")" : ""));
        }
    }
    function selectVertex(i, focus) {
        if (!outline) return;
        outline.sel = i;
        if (focus && vertEls[i]) vertEls[i].focus({ preventScroll: true });
        schedule();
    }

    function emitOutline(commit) {
        if (!outline) return;
        const pts = outline.pts.map((p) => ({ x: p.x, y: p.y }));
        if (outline.onChange) outline.onChange(pts);
        if (commit && outline.onCommit) outline.onCommit(pts, cutList());
    }

    /** 'Cu 내부를 자른 변'의 번호(작은 것부터). */
    function cutList() {
        const out = [];
        for (let i = 0; i < outline.cuts.length; i++) if (outline.cuts[i]) out.push(i);
        return out;
    }
    function toggleCut(i) {
        if (!outline || !outline.editable || !outline.onCuts || i < 0 || i >= outline.cuts.length) return;
        pushHistory("outline");
        outline.cuts[i] = !outline.cuts[i];
        schedule();
        rebuildLegend();
        say((outline.cuts[i] ? "Cu 내부를 자른 변으로 표시했습니다. " : "표시를 풀었습니다. ") + "표시한 변 " + cutList().length + "개.");
        outline.onCuts(cutList());
    }
    function setCutPick(on) {
        cutPick = !!on;
        root.classList.toggle("is-cutpick", cutPick);
        schedule();
    }
    /** 변 i에 꼭짓점을 넣은 뒤의 표시: 나뉜 두 변이 물려받는다. */
    function splitCut(i) {
        outline.cuts.splice(i + 1, 0, outline.cuts[i]);
    }
    /** 꼭짓점 i를 지운 뒤의 표시: 합쳐진 변은 두 변이 모두 표시돼 있을 때만 남는다. */
    function mergeCut(i) {
        const n = outline.cuts.length;
        const prev = (i - 1 + n) % n;
        outline.cuts[prev] = outline.cuts[prev] && outline.cuts[i];
        outline.cuts.splice(i, 1);
    }

    /** 꼭짓점 i를 (x, y)로 옮겨 본다. 꼬이면 옮기지 않고 false. */
    function tryMoveVertex(i, x, y) {
        const next = outline.pts.slice();
        next[i] = { x: round2(clamp(x, 0, W)), y: round2(clamp(y, 0, H)) };
        if (polygonInvalid(next)) return false;
        outline.pts = next;
        return true;
    }

    function insertVertex(edgeIndex, p) {
        const n = outline.pts.length;
        const a = outline.pts[edgeIndex];
        const b = outline.pts[(edgeIndex + 1) % n];
        const q = p || { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 };
        const next = outline.pts.slice();
        next.splice(edgeIndex + 1, 0, { x: round2(clamp(q.x, 0, W)), y: round2(clamp(q.y, 0, H)) });
        if (polygonInvalid(next)) {
            warn("여기에는 꼭짓점을 넣을 수 없습니다(윤곽이 꼬입니다).");
            return;
        }
        pushHistory("outline");
        outline.pts = next;
        splitCut(edgeIndex);
        outline.sel = edgeIndex + 1;
        buildOutline(edgeIndex + 1);
        schedule();
        say("꼭짓점을 넣었습니다. 꼭짓점이 " + next.length + "개입니다.");
        emitOutline(true);
    }

    function deleteVertex(i) {
        if (outline.pts.length <= 3) {
            warn("꼭짓점은 3개보다 적게 할 수 없습니다.");
            return;
        }
        const next = outline.pts.slice();
        next.splice(i, 1);
        if (polygonInvalid(next)) {
            warn("이 꼭짓점을 지우면 윤곽이 꼬여 지울 수 없습니다.");
            return;
        }
        pushHistory("outline");
        outline.pts = next;
        mergeCut(i);
        const nsel = Math.min(i, next.length - 1);
        outline.sel = nsel;
        buildOutline(nsel);
        schedule();
        say("꼭짓점을 지웠습니다. 꼭짓점이 " + next.length + "개입니다. 되돌리려면 Ctrl+Z.");
        emitOutline(true);
    }

    /** 변 i 가운데에 꼭짓점을 넣고(onCommit은 부르지 않는다) 새 꼭짓점 번호를 돌려준다. 꼬이면 -1. */
    function insertAtMid(i) {
        const n = outline.pts.length;
        const a = outline.pts[i];
        const b = outline.pts[(i + 1) % n];
        const next = outline.pts.slice();
        next.splice(i + 1, 0, { x: round2((a.x + b.x) / 2), y: round2((a.y + b.y) / 2) });
        if (polygonInvalid(next)) {
            warn("여기에는 꼭짓점을 넣을 수 없습니다(윤곽이 꼬입니다).");
            return -1;
        }
        pushHistory("outline");
        outline.pts = next;
        splitCut(i);
        outline.sel = i + 1;
        buildOutline(i + 1);
        schedule();
        return i + 1;
    }

    // ── 다각형 그리기 ──
    let dEls = null;
    function buildDraw() {
        clear(gDraw);
        dEls = null;
        if (!draw) return;
        dEls = {
            fill: s("path", { class: "v-draw-fill" }),
            under: s("path", { class: "v-draw-under" }),
            line: s("path", { class: "v-draw" }),
            rubUnder: s("line", { class: "v-draw-rubber-under" }),
            rub: s("line", { class: "v-draw-rubber" }),
            close: s("circle", { class: "v-draw-close", r: CLOSE_PX }),
            dots: s("g", { class: "v-draw-dots" }),
            cross: s("g", { class: "v-draw-cross" },
                s("path", { class: "v-draw-cross-under", d: "M-11 0H-3M3 0H11M0 -11V-3M0 3V11" }),
                s("path", { class: "v-draw-cross-line", d: "M-11 0H-3M3 0H11M0 -11V-3M0 3V11" }))
        };
        draw.pts.forEach((p, i) => {
            dEls.dots.appendChild(s("circle", { class: i === 0 ? "v-draw-pt is-first" : "v-draw-pt", r: i === 0 ? 5.5 : 4 }));
        });
        gDraw.append(dEls.fill, dEls.under, dEls.line, dEls.rubUnder, dEls.rub, dEls.close, dEls.dots, dEls.cross);
        placeDraw();
    }
    /** 지금 고무줄 선의 끝(마우스나 십자 표시, 원본 화소). 없으면 null. */
    function drawTarget() {
        if (!draw) return null;
        const t = draw.src === "kb" ? draw.kb : draw.mouse;
        return t ? { x: clamp(t.x, 0, W), y: clamp(t.y, 0, H) } : null;
    }
    function nearFirst(t) {
        if (!draw || draw.pts.length < 3 || !t) return false;
        const f = draw.pts[0];
        return Math.hypot(SX(f.x) - SX(t.x), SY(f.y) - SY(t.y)) <= CLOSE_PX;
    }
    /** 마지막 점에서 q로 가는 선이 앞의 선과 겹치는지. closing이면 q는 첫 점이다. */
    function drawCrosses(q, closing) {
        const pts = draw.pts;
        const n = pts.length;
        if (n < 2) return false;
        const a = pts[n - 1];
        for (let j = closing ? 1 : 0; j < n - 2; j++) {
            if (segmentsIntersect(pts[j], pts[j + 1], a, q)) return true;
        }
        return false;
    }
    function placeDraw() {
        if (!dEls) return;
        const pts = draw.pts;
        const t = drawTarget();
        const closable = nearFirst(t);
        root.classList.toggle("is-closable", closable);
        const d = polyD(pts, false);
        dEls.under.setAttribute("d", d);
        dEls.line.setAttribute("d", d);
        dEls.fill.setAttribute("d", closable ? polyD(pts, true) : "");
        const dots = dEls.dots.children;
        for (let i = 0; i < pts.length && i < dots.length; i++) {
            dots[i].setAttribute("cx", r1(SX(pts[i].x)));
            dots[i].setAttribute("cy", r1(SY(pts[i].y)));
        }
        if (pts.length) {
            dEls.close.setAttribute("cx", r1(SX(pts[0].x)));
            dEls.close.setAttribute("cy", r1(SY(pts[0].y)));
        }
        dEls.close.classList.toggle("is-on", closable);
        const showRub = pts.length > 0 && !!t;
        for (const el of [dEls.rub, dEls.rubUnder]) el.classList.toggle("is-hidden", !showRub);
        if (showRub) {
            const a = pts[pts.length - 1];
            const b = closable ? pts[0] : t;
            for (const el of [dEls.rub, dEls.rubUnder]) {
                el.setAttribute("x1", r1(SX(a.x))); el.setAttribute("y1", r1(SY(a.y)));
                el.setAttribute("x2", r1(SX(b.x))); el.setAttribute("y2", r1(SY(b.y)));
            }
            dEls.rub.classList.toggle("is-bad", drawCrosses(b, closable));
        }
        const kb = draw.src === "kb" && draw.kb;
        dEls.cross.classList.toggle("is-hidden", !kb);
        if (kb) dEls.cross.setAttribute("transform", "translate(" + r1(SX(draw.kb.x)) + " " + r1(SY(draw.kb.y)) + ")");
    }
    function drawCount() {
        const n = draw.pts.length;
        return n >= 3 ? "점 " + n + "개. 첫 점을 누르거나 Enter로 닫습니다." : "점 " + n + "개.";
    }
    /** 점 하나를 더한다(원본 화소). 첫 점 근처면 닫는다. */
    function drawAdd(p) {
        const q = { x: round2(clamp(p.x, 0, W)), y: round2(clamp(p.y, 0, H)) };
        if (nearFirst(q)) { closeDraw(); return; }
        if (draw.pts.length >= DRAW_MAX_POINTS) { warn("점은 " + DRAW_MAX_POINTS + "개까지 찍을 수 있습니다. Enter로 닫아 주세요."); return; }
        for (const r of draw.pts) {
            if (Math.abs(r.x - q.x) < 0.5 && Math.abs(r.y - q.y) < 0.5) { say("이미 찍은 점입니다. 다른 곳을 찍으세요."); return; }
        }
        if (drawCrosses(q, false)) { warn("선이 서로 겹칩니다. 다른 곳을 찍으세요."); return; }
        draw.pts.push(q);
        buildDraw();
        say(drawCount());
    }
    function drawUndo() {
        if (!draw.pts.length) { say("지울 점이 없습니다. 그만두려면 Esc."); return; }
        draw.pts.pop();
        buildDraw();
        say("마지막 점을 지웠습니다. " + drawCount());
    }
    /** 누름 한 번(끌기 아님). 첫 점 근처면 닫고, 바로 앞 누름과 가까우면 두 번 누름으로 닫는다. */
    function drawClick(p, sx, sy) {
        const now = performance.now();
        const lc = draw.lastClick;
        draw.lastClick = { t: now, sx, sy };
        if (nearFirst(p)) { closeDraw(); return; }
        if (lc && now - lc.t < DBL_MS && Math.hypot(sx - lc.sx, sy - lc.sy) < 8) {
            draw.lastClick = null;
            if (draw.pts.length >= 3) closeDraw();
            else say("점이 3개 이상이어야 닫을 수 있습니다.");
            return;
        }
        drawAdd(p);
    }
    function closeDraw() {
        if (!draw) return;
        const pts = draw.pts;
        if (pts.length < 3) { say("점이 3개 이상이어야 닫을 수 있습니다."); return; }
        if (polygonInvalid(pts)) { warn("선이 서로 겹칩니다. 마지막 점을 지우고(Backspace) 다시 찍으세요."); return; }
        if (Math.abs(polygonArea(pts)) < DRAW_MIN_AREA) { warn("넓이가 너무 작습니다. 점을 더 넓게 찍으세요."); return; }
        const out = pts.map((q) => ({ x: q.x, y: q.y }));
        const cb = draw.onDone;
        endDraw();
        say("윤곽을 닫았습니다. 꼭짓점 " + out.length + "개.");
        if (cb) cb(out);
    }
    function endDraw() {
        draw = null;
        if (drag && drag.type === "draw") drag = null;
        root.classList.remove("is-drawing", "is-closable", "is-panning");
        buildDraw();
        buildOutline();
        schedule();
    }
    /**
     * 다각형 그리기를 시작한다. 이미 그리는 중이면 앞의 것을 취소(onCancel)하고 새로 시작한다.
     * @param {{onDone?: (points: {x:number,y:number}[]) => void, onCancel?: () => void}} [so]
     *        points는 원본 화소 좌표(0..W, 0..H로 자름), 꼭짓점 3개 이상, 자기 교차 없음.
     * @returns {boolean} 시작했는지(영상 크기를 모르면 false)
     */
    function startPolygonDraw(so) {
        const opt = so || {};
        if (draw) cancelPolygonDraw();
        if (!W || !H) { say("영상을 먼저 불러와 주세요."); return false; }
        if (drag) { drag = null; root.classList.remove("is-panning"); }
        draw = { pts: [], mouse: null, kb: null, src: "mouse", onDone: opt.onDone, onCancel: opt.onCancel, lastClick: null };
        if (outline) outline.sel = -1;
        root.classList.add("is-drawing");
        buildOutline();
        buildDraw();
        viewport.focus({ preventScroll: true });
        schedule();
        say("점을 찍어 pad 윤곽을 그립니다. 첫 점을 누르면 닫힙니다. Esc 취소");
        return true;
    }
    /** 그리기를 그만둔다(onCancel을 부른다). 그리는 중이 아니면 false. */
    function cancelPolygonDraw() {
        if (!draw) return false;
        const cb = draw.onCancel;
        endDraw();
        say("그리기를 취소했습니다.");
        if (cb) cb();
        return true;
    }
    /** 키보드 십자 표시를 옮긴다. 처음이면 마지막 점(없으면 보기 칸 가운데)에서 시작한다. */
    function drawMoveKb(dx, dy) {
        if (!draw.kb) {
            const last = draw.pts[draw.pts.length - 1];
            measure();
            draw.kb = last ? { x: last.x, y: last.y } : { x: (vw / 2 - view.tx) / view.z, y: (vh / 2 - view.ty) / view.z };
        }
        draw.kb = { x: clamp(Math.round(draw.kb.x + dx), 0, W), y: clamp(Math.round(draw.kb.y + dy), 0, H) };
        draw.src = "kb";
        ensureVisible(draw.kb.x, draw.kb.y);
        schedule();
        say("십자 x " + fmtPx(draw.kb.x) + ", y " + fmtPx(draw.kb.y) + (nearFirst(draw.kb) ? ". Space로 닫기" : ""));
    }
    /** 그리기 중 키. 처리했으면 true. 확대·축소 키는 false로 돌려 보통 처리에 맡긴다. */
    function drawKey(e) {
        const k = e.key;
        const mod = e.ctrlKey || e.metaKey;
        if (mod && (k === "z" || k === "Z")) { e.preventDefault(); drawUndo(); return true; }
        if (mod) return true;
        if (k === "Escape") { e.preventDefault(); cancelPolygonDraw(); return true; }
        if (k === "Enter") { e.preventDefault(); closeDraw(); return true; }
        if (k === "Backspace" || k === "Delete") { e.preventDefault(); drawUndo(); return true; }
        if (k === " ") {
            e.preventDefault();
            if (e.repeat) return true;
            if (!draw.kb) { drawMoveKb(0, 0); say("화살표로 십자 표시를 옮기고 Space로 점을 찍습니다."); return true; }
            draw.src = "kb";
            drawAdd(draw.kb);
            return true;
        }
        const big = e.shiftKey ? 10 : 1;
        const dx = k === "ArrowLeft" ? -1 : k === "ArrowRight" ? 1 : 0;
        const dy = k === "ArrowUp" ? -1 : k === "ArrowDown" ? 1 : 0;
        if (dx || dy) { e.preventDefault(); drawMoveKb(dx * big, dy * big); return true; }
        if (k === "+" || k === "=" || k === "-" || k === "_" || k === "0" || k === "9" || k === "1") return false;
        if (k === "Tab") return false;
        return true;
    }

    // ── 접합선 ──
    let bondEls = null;
    let acceptBtn = null;
    function bondY(x) {
        return bond.y0 + bond.slope * x;
    }
    // 그릴 가로 범위. 주지 않았으면 영상 전체(영상을 나중에 불러와도 맞는다).
    function bx0() {
        return bond.x0 === null ? 0 : bond.x0;
    }
    function bx1() {
        const x = bond.x1 === null ? W : bond.x1;
        return x > bx0() ? x : bx0() + 1;
    }
    function buildBond(focusRole) {
        const hadFocus = gBond.contains(document.activeElement) || floatBox.contains(document.activeElement);
        if (focusRole === undefined && hadFocus) focusRole = roleKey(document.activeElement) || "bond";
        clear(gBond);
        clear(floatBox);
        bondEls = null;
        acceptBtn = null;
        if (!bond) return;
        const cls = "v-bond is-" + bond.state;
        bondEls = {
            under: s("line", { class: "v-bond-under" }),
            line: s("line", { class: cls }),
            hit: null, ends: []
        };
        gBond.append(bondEls.under, bondEls.line);
        if (bond.editable) {
            bondEls.hit = s("line", { class: "v-bond-hit", "data-role": "bond", tabindex: "0", role: "button" });
            gBond.appendChild(bondEls.hit);
            for (let k = 0; k < 2; k++) {
                const g = s("g", { class: "v-bond-end", "data-role": "bond-end", "data-end": String(k), tabindex: "0", role: "button" },
                    s("rect", { class: "v-bond-end-hit", x: -12, y: -12, width: 24, height: 24 }),
                    s("rect", { class: "v-bond-end-box", x: -6, y: -6, width: 12, height: 12, rx: 2 }));
                gBond.appendChild(g);
                bondEls.ends.push(g);
            }
        }
        if (bond.state === "candidate" && bond.onAccept) {
            acceptBtn = h("button", { type: "button", class: "ui-btn ui-btn--small ui-btn--primary ui-viewer-accept" },
                icon("check"), h("span", { text: bond.accepting ? "검토 반영 중" : bond.acceptLabel || "이 후보 그대로 사용" }));
            acceptBtn.disabled = !!bond.accepting;
            acceptBtn.addEventListener("click", () => acceptBond(), sig);
            floatBox.appendChild(acceptBtn);
        }
        placeBond();
        if (focusRole === "bond" && bondEls.hit) bondEls.hit.focus({ preventScroll: true });
        else if (focusRole && focusRole.startsWith("end") && bondEls.ends[Number(focusRole.slice(3))]) bondEls.ends[Number(focusRole.slice(3))].focus({ preventScroll: true });
    }
    function placeBond() {
        if (!bondEls) return;
        const xa = bx0();
        const xb = bx1();
        const ya = bondY(xa);
        const yb = bondY(xb);
        const set = (el) => {
            el.setAttribute("x1", r1(SX(xa))); el.setAttribute("y1", r1(SY(ya)));
            el.setAttribute("x2", r1(SX(xb))); el.setAttribute("y2", r1(SY(yb)));
        };
        set(bondEls.under);
        set(bondEls.line);
        const stateText = BOND_LABELS[bond.state] || BOND_LABELS.auto;
        if (bondEls.hit) {
            set(bondEls.hit);
            bondEls.hit.setAttribute("aria-label", "접합선 " + stateText + ": 왼쪽 y " + fmtPx(ya) + ", 오른쪽 y " + fmtPx(yb) + ". 위아래 화살표로 선 전체 옮기기" + (bond.state === "candidate" && bond.onAccept ? ", Enter로 이 후보 그대로 사용" : ""));
        }
        bondEls.ends.forEach((g, k) => {
            const x = k === 0 ? xa : xb;
            const y = k === 0 ? ya : yb;
            g.setAttribute("transform", "translate(" + r1(SX(x)) + " " + r1(SY(y)) + ")");
            g.setAttribute("aria-label", "접합선 " + (k === 0 ? "왼쪽" : "오른쪽") + " 끝: y " + fmtPx(y) + ". 위아래 화살표로 기울기 바꾸기");
        });
        if (acceptBtn) {
            // 보기 칸 위쪽 가운데에 고정해 띄운다. 선 가까이에 두면 pad 윤곽 꼭짓점이나 선 끝 손잡이를 가려
            // 끌 수 없었다(이미지는 맞춤 배율에서 위아래에 여백이 있다).
            const mx = Math.max(90, vw / 2);
            const my = 8;
            acceptBtn.style.left = r1(mx) + "px";
            acceptBtn.style.top = r1(my) + "px";
        }
    }
    function emitBond(commit) {
        if (!bond) return;
        const v = { y0: round3(bond.y0), slope: round6(bond.slope), state: bond.state };
        if (bond.onChange) bond.onChange(v);
        if (commit && bond.onCommit) bond.onCommit(v);
    }
    function bondToManual() {
        if (bond.state !== "manual") {
            bond.state = "manual";
            buildBond(document.activeElement && document.activeElement.dataset ? roleKey(document.activeElement) : null);
            rebuildLegend();
        }
    }
    function roleKey(el) {
        const r = el.getAttribute && el.getAttribute("data-role");
        if (r === "bond") return "bond";
        if (r === "bond-end") return "end" + el.getAttribute("data-end");
        return null;
    }
    /**
     * 지금 후보를 위치를 바꾸지 않고 그대로 쓰기로 확인한다. 선을 옮기는 것이 아니라서 onCommit을 부르지 않는다.
     * 표시는 서버가 저장했다고 답한 뒤(setBond로 새 상태가 들어올 때) 바뀐다.
     */
    function acceptBond() {
        if (!bond || bond.state !== "candidate" || !bond.onAccept || bond.accepting) return;
        const b = bond;
        b.accepting = true;
        buildBond("bond");
        schedule();
        say("검토 반영 중입니다.");
        Promise.resolve(b.onAccept()).then((ok) => {
            if (destroyed) return;
            if (ok) say("접합선 후보를 그대로 쓰기로 확인했습니다.");
            if (bond !== b) return;
            b.accepting = false;
            buildBond();
            schedule();
        });
    }
    /** 아직 보내지 않은 키보드 옮기기를 바로 보낸다([완료]를 바로 눌러도 옮긴 것이 사라지지 않게). */
    function flushEdits() {
        if (!kbTimer) return;
        clearTimeout(kbTimer);
        kbTimer = null;
        const kind = kbBurst ? kbBurst.kind : null;
        kbBurst = null;
        if (kind === "outline") emitOutline(true);
        else if (kind === "bond") emitBond(true);
        else if (kind === "count") emitCount(true);
    }
    function moveBondEnd(k, y) {
        const xf = k === 0 ? bx1() : bx0();
        const xm = k === 0 ? bx0() : bx1();
        const yf = bondY(xf);
        if (xm === xf) return;
        const ym = clamp(y, 0, H);
        bond.slope = (ym - yf) / (xm - xf);
        bond.y0 = yf - bond.slope * xf;
    }

    // ── 수동 세기(시험선 위 경계 찍기) ──
    let cEls = null;
    function buildCount(focusMark) {
        const hadFocus = gCount.contains(document.activeElement);
        const wasLine = hadFocus && document.activeElement.getAttribute("data-role") === "count";
        if (focusMark === undefined && hadFocus && document.activeElement.getAttribute("data-role") === "mark") focusMark = Number(document.activeElement.getAttribute("data-i"));
        clear(gCount);
        cEls = null;
        if (!count) return;
        cEls = {
            gap: s("path", { class: "v-count-gap" }),
            under: s("path", { class: "v-count-under" }),
            line: s("path", { class: "v-count" }),
            hit: null, cursor: null, marks: []
        };
        gCount.append(cEls.gap, cEls.under, cEls.line);
        if (count.editable) {
            cEls.hit = s("line", { class: "v-count-hit", "data-role": "count", tabindex: "0", role: "button" });
            cEls.cursor = s("g", { class: "v-cursor" }, s("line", { class: "v-cursor-line" }));
            gCount.append(cEls.hit, cEls.cursor);
        }
        const gm = s("g", { class: "v-marks" });
        count.marks.forEach((t, i) => {
            const g = s("g", { class: "v-mark", "data-role": count.editable ? "mark" : null, "data-i": String(i), tabindex: count.editable ? "0" : null, role: count.editable ? "button" : null },
                s("line", { class: "v-mark-tick-under" }), s("line", { class: "v-mark-tick" }),
                s("circle", { class: "v-mark-hit", r: 10 }), s("circle", { class: "v-mark-dot", r: 4.5 }));
            gm.appendChild(g);
            cEls.marks.push(g);
        });
        gCount.appendChild(gm);
        placeCount();
        if (focusMark !== undefined && cEls.marks.length) cEls.marks[Math.min(focusMark, cEls.marks.length - 1)].focus({ preventScroll: true });
        else if (wasLine && cEls.hit) cEls.hit.focus({ preventScroll: true });
        else if (hadFocus) viewport.focus({ preventScroll: true });
    }
    function countPoint(t) {
        const c = count.pos + 0.5;
        return count.dir === "h" ? { x: t, y: c } : { x: c, y: t };
    }
    function countExtent() {
        const runs = count.runs && count.runs.length ? count.runs : [[0, count.dir === "h" ? W : H]];
        let a = Infinity;
        let b = -Infinity;
        for (const r of runs) { a = Math.min(a, r[0]); b = Math.max(b, r[1]); }
        return [a, b];
    }
    function placeCount() {
        if (!cEls) return;
        const full = count.dir === "h" ? [0, W] : [0, H];
        cEls.gap.setAttribute("d", polyD([countPoint(full[0]), countPoint(full[1])], false));
        let d = "";
        for (const r of count.runs) d += polyD([countPoint(r[0]), countPoint(r[1])], false);
        cEls.under.setAttribute("d", d);
        cEls.line.setAttribute("d", d);
        const tick = 9;
        if (cEls.hit) {
            const a = countPoint(full[0]);
            const b = countPoint(full[1]);
            cEls.hit.setAttribute("x1", r1(SX(a.x))); cEls.hit.setAttribute("y1", r1(SY(a.y)));
            cEls.hit.setAttribute("x2", r1(SX(b.x))); cEls.hit.setAttribute("y2", r1(SY(b.y)));
            cEls.hit.setAttribute("aria-label", "세는 시험선: 표식 " + count.marks.length + "개. 화살표로 표시를 옮기고 Enter로 표식 찍기. 지금 표시 위치 " + fmtPx(count.cursor) + ". N은 다음 구간, P는 앞 구간");
            const cp = countPoint(count.cursor);
            const cl = cEls.cursor.firstChild;
            const X = SX(cp.x);
            const Y = SY(cp.y);
            if (count.dir === "h") { cl.setAttribute("x1", r1(X)); cl.setAttribute("x2", r1(X)); cl.setAttribute("y1", r1(Y - 16)); cl.setAttribute("y2", r1(Y + 16)); }
            else { cl.setAttribute("y1", r1(Y)); cl.setAttribute("y2", r1(Y)); cl.setAttribute("x1", r1(X - 16)); cl.setAttribute("x2", r1(X + 16)); }
        }
        count.marks.forEach((t, i) => {
            const g = cEls.marks[i];
            if (!g) return;
            const p = countPoint(t);
            const X = SX(p.x);
            const Y = SY(p.y);
            g.setAttribute("transform", "translate(" + r1(X) + " " + r1(Y) + ")");
            for (const ln of g.querySelectorAll("line")) {
                if (count.dir === "h") { ln.setAttribute("x1", "0"); ln.setAttribute("x2", "0"); ln.setAttribute("y1", String(-tick)); ln.setAttribute("y2", String(tick)); }
                else { ln.setAttribute("y1", "0"); ln.setAttribute("y2", "0"); ln.setAttribute("x1", String(-tick)); ln.setAttribute("x2", String(tick)); }
            }
            if (count.editable) g.setAttribute("aria-label", "표식 " + (i + 1) + "/" + count.marks.length + ": " + (count.dir === "h" ? "x " : "y ") + fmtPx(t) + ". 화살표로 옮기기, Delete로 지우기");
        });
    }
    function runOf(t) {
        for (let i = 0; i < count.runs.length; i++) {
            const r = count.runs[i];
            if (t >= r[0] && t <= r[1]) return i;
        }
        return -1;
    }
    function alongOf(p) {
        return count.dir === "h" ? p.x : p.y;
    }
    function acrossDistPx(p) {
        const c = count.pos + 0.5;
        return Math.abs((count.dir === "h" ? p.y : p.x) - c) * view.z;
    }
    function sortedMarks() {
        return count.marks.slice().sort((a, b) => a - b);
    }
    function emitCount(commit) {
        if (!count) return;
        const marks = sortedMarks();
        if (count.onChange) count.onChange(marks);
        if (commit && count.onCommit) count.onCommit(marks);
    }
    /** 구간 r 안쪽(양 끝에서 COUNT_END_GAP 떨어진 곳)으로 자른다. 구간이 아주 짧으면 가운데. */
    function innerClamp(t, r) {
        const lo = r[0] + COUNT_END_GAP;
        const hi = r[1] - COUNT_END_GAP;
        return lo > hi ? (r[0] + r[1]) / 2 : clamp(t, lo, hi);
    }
    function nearRunEnd(t) {
        const i = runOf(t);
        if (i < 0) return false;
        const r = count.runs[i];
        return t - r[0] < COUNT_END_GAP || r[1] - t < COUNT_END_GAP;
    }
    function addMark(t) {
        if (runOf(t) < 0) {
            say("Cu 구간(진한 선) 위를 눌러 주세요. 선이 끊긴 곳은 세지 않습니다.");
            return false;
        }
        // 선이 끝나는 곳(옆벽·접합선·pad 끝·영상 테두리)은 경계로 세지 않는다. 끝은 서버가 끝 규칙으로 따로 센다.
        if (nearRunEnd(t)) {
            say("선이 끝나는 곳(옆벽·접합선·pad 끝)은 누르지 않습니다. grain과 grain 사이 경계만 눌러 주세요.");
            return false;
        }
        pushHistory("count");
        count.marks.push(round2(t));
        count.marks.sort((a, b) => a - b);
        buildCount();
        schedule();
        say("표식 " + count.marks.length + "개.");
        emitCount(true);
        return true;
    }
    function deleteMark(i, focusAfter) {
        pushHistory("count");
        count.marks.splice(i, 1);
        buildCount(focusAfter ? Math.min(i, count.marks.length - 1) : undefined);
        if (focusAfter && !count.marks.length && cEls && cEls.hit) cEls.hit.focus({ preventScroll: true });
        schedule();
        say("표식을 지웠습니다. 표식 " + count.marks.length + "개. 되돌리려면 Ctrl+Z.");
        emitCount(true);
    }
    /** 세는 선을 따라 화면 한 칸씩 옮긴다(+1 다음, -1 앞). */
    function countStep(dir) {
        if (!count) return;
        measure();
        if (view.z < (count.followZoom || 2)) view.z = Math.min(o.maxZoom, count.followZoom || 2);
        const visible = (count.dir === "h" ? vw : vh) / view.z;
        const stepLen = Math.max(8, visible * 0.8);
        const [a, b] = countExtent();
        const nSeg = Math.max(1, Math.ceil((b - a) / stepLen));
        count.seg = clamp((count.seg === undefined || count.seg === null ? -1 : count.seg) + dir, 0, nSeg - 1);
        const center = Math.min(b, a + stepLen * (count.seg + 0.5));
        // 키보드 표시도 이 구간의 처음으로 옮긴다.
        count.cursor = Math.round(clamp(center - stepLen / 2, a, b));
        const p = countPoint(center);
        fitMode = false;
        view.tx = vw / 2 - p.x * view.z;
        view.ty = vh / 2 - p.y * view.z;
        clampView();
        schedule();
        say("구간 " + (count.seg + 1) + "/" + nSeg + ". 표식 " + count.marks.length + "개.");
    }

    // ── 되돌리기 ──
    function snapshot(kind) {
        if (kind === "outline" && outline) return { kind, data: outline.pts.map((p) => ({ x: p.x, y: p.y })), cuts: outline.cuts.slice() };
        if (kind === "bond" && bond) return { kind, data: { y0: bond.y0, slope: bond.slope, state: bond.state } };
        if (kind === "count" && count) return { kind, data: count.marks.slice() };
        return null;
    }
    function pushHistory(kind) {
        const snap = snapshot(kind);
        if (!snap) return;
        hist.push(snap);
        if (hist.length > HISTORY_MAX) hist.shift();
        redoStack = [];
    }
    function restore(snap) {
        if (snap.kind === "outline" && outline) {
            const same = snap.data.length === outline.pts.length && snap.data.every((p, i) => p.x === outline.pts[i].x && p.y === outline.pts[i].y);
            outline.pts = snap.data.map((p) => ({ x: p.x, y: p.y }));
            outline.cuts = snap.cuts.slice();
            outline.sel = Math.min(outline.sel, outline.pts.length - 1);
            buildOutline();
            rebuildLegend();
            // 모양은 그대로이고 표시만 되돌렸으면 표시만 보낸다(ROI를 고친 것으로 남지 않게).
            if (same && outline.onCuts) outline.onCuts(cutList());
            else emitOutline(true);
        } else if (snap.kind === "bond" && bond) {
            bond.y0 = snap.data.y0;
            bond.slope = snap.data.slope;
            bond.state = snap.data.state;
            buildBond();
            rebuildLegend();
            // 옮기기 전(자동·후보)으로 되돌리면 자동 선을 다시 쓴다. 같은 자리의 선을 '직접 위치 수정'으로 보내지 않는다.
            if (bond.state !== "manual" && bond.onRevert) bond.onRevert();
            else emitBond(true);
        } else if (snap.kind === "count" && count) {
            count.marks = snap.data.slice();
            buildCount();
            emitCount(true);
        }
        schedule();
    }
    function undo() {
        const snap = hist.pop();
        if (!snap) { say("되돌릴 것이 없습니다."); return false; }
        const cur = snapshot(snap.kind);
        if (cur) redoStack.push(cur);
        restore(snap);
        say("되돌렸습니다.");
        return true;
    }
    function redo() {
        const snap = redoStack.pop();
        if (!snap) { say("다시 할 것이 없습니다."); return false; }
        const cur = snapshot(snap.kind);
        if (cur) hist.push(cur);
        restore(snap);
        say("다시 했습니다.");
        return true;
    }

    // 키보드로 잇달아 옮길 때 되돌리기 한 단계로 묶고, 손을 뗀 뒤 한 번만 onCommit을 부른다.
    let kbBurst = null;
    let kbTimer = null;
    function keyMoveBegin(kind) {
        if (kbTimer && kbBurst?.kind !== kind) flushEdits();
        const now = performance.now();
        if (!kbBurst || kbBurst.kind !== kind || now - kbBurst.t > 1200) pushHistory(kind);
        kbBurst = { kind, t: now };
        if (kbTimer) clearTimeout(kbTimer);
        kbTimer = setTimeout(() => {
            kbTimer = null;
            if (kind === "outline") emitOutline(true);
            else if (kind === "bond") emitBond(true);
            else if (kind === "count") emitCount(true);
        }, 450);
    }

    // ── 알림 ──
    let lastWarn = 0;
    function warn(text) {
        say(text);
        const now = performance.now();
        if (now - lastWarn > 1500) {
            lastWarn = now;
            toast.warn(text);
        }
        root.classList.add("is-refused");
        setTimeout(() => root.classList.remove("is-refused"), 300);
    }
    function say(text) {
        statusEl.textContent = text;
    }

    // ── 마우스·손가락 ──
    let drag = null;
    let lastEdgeDown = null;
    viewport.addEventListener("pointerdown", (e) => {
        if (e.button === 2) return;
        // 보기 위에 띄운 단추(접합선 수락 등)는 단추 스스로 처리한다(끌기로 잡으면 click이 단추에 가지 않는다).
        if (e.target.closest && e.target.closest("button, input, select, a, label")) return;
        if (draw) {
            // 그리기 중: 누르면 점, 끌면 화면 옮기기(가운데 단추는 늘 옮기기). 다른 손잡이는 잡지 않는다.
            if (document.activeElement !== viewport) viewport.focus({ preventScroll: true });
            const p0 = toImage(e);
            drag = { type: e.button === 1 ? "pan" : "draw", sx: e.clientX, sy: e.clientY, tx: view.tx, ty: view.ty, moved: e.button === 1, p: p0 };
            viewport.setPointerCapture(e.pointerId);
            e.preventDefault();
            return;
        }
        const t = e.target.closest ? e.target.closest("[data-role]") : null;
        const role = t ? t.getAttribute("data-role") : null;
        const p = toImage(e);
        if (!t || role === "edge" || role === "count") {
            if (document.activeElement !== viewport && !viewport.contains(document.activeElement)) viewport.focus({ preventScroll: true });
        }
        if (e.button === 1) {
            e.preventDefault();
            drag = { type: "pan", sx: e.clientX, sy: e.clientY, tx: view.tx, ty: view.ty, moved: true };
        } else if (role === "vertex" && outline && outline.editable) {
            const i = Number(t.getAttribute("data-i"));
            selectVertex(i, true);
            drag = { type: "vertex", i, sx: e.clientX, sy: e.clientY, before: snapshot("outline"), moved: false, refused: false };
        } else if (role === "mid" && outline && outline.editable) {
            // ＋ 손잡이: 바로 꼭짓점을 넣고, 그대로 끌면 넣은 꼭짓점을 옮긴다(되돌리기는 넣기와 옮기기가 한 단계).
            const ni = insertAtMid(Number(t.getAttribute("data-i")));
            if (ni < 0) { e.preventDefault(); return; }
            drag = { type: "vertex", i: ni, sx: e.clientX, sy: e.clientY, before: null, moved: false, refused: false, inserted: true };
        } else if (role === "bond" && bond && bond.editable) {
            t.focus({ preventScroll: true });
            drag = { type: "bond", sx: e.clientX, sy: e.clientY, py: p.y, y0: bond.y0, before: snapshot("bond"), moved: false };
        } else if (role === "bond-end" && bond && bond.editable) {
            t.focus({ preventScroll: true });
            drag = { type: "bond-end", k: Number(t.getAttribute("data-end")), sx: e.clientX, sy: e.clientY, before: snapshot("bond"), moved: false };
        } else if (role === "mark" && count && count.editable) {
            const i = Number(t.getAttribute("data-i"));
            drag = { type: "mark", i, sx: e.clientX, sy: e.clientY, run: runOf(count.marks[i]), before: snapshot("count"), moved: false };
        } else {
            if (role === "edge" && cutPick && outline && outline.editable) {
                e.preventDefault();
                toggleCut(Number(t.getAttribute("data-i")));
                return;
            }
            if (role === "edge" && outline && outline.editable) {
                const i = Number(t.getAttribute("data-i"));
                const now = performance.now();
                if (lastEdgeDown && lastEdgeDown.i === i && now - lastEdgeDown.t < DBL_MS && Math.hypot(e.clientX - lastEdgeDown.x, e.clientY - lastEdgeDown.y) < 8) {
                    lastEdgeDown = null;
                    e.preventDefault();
                    insertVertex(i, projectOnEdge(i, p));
                    return;
                }
                lastEdgeDown = { i, t: now, x: e.clientX, y: e.clientY };
            }
            drag = { type: "pan", sx: e.clientX, sy: e.clientY, tx: view.tx, ty: view.ty, moved: false, p };
        }
        viewport.setPointerCapture(e.pointerId);
        e.preventDefault();
    }, sig);

    viewport.addEventListener("pointermove", (e) => {
        const p = toImage(e);
        if (W && p.x >= 0 && p.y >= 0 && p.x < W && p.y < H) posEl.textContent = "x " + Math.floor(p.x) + " · y " + Math.floor(p.y);
        else posEl.textContent = "";
        if (draw) {
            draw.mouse = { x: p.x, y: p.y };
            draw.src = "mouse";
            schedule();
        }
        if (!drag) return;
        const dist = Math.hypot(e.clientX - drag.sx, e.clientY - drag.sy);
        if (!drag.moved && dist < CLICK_SLOP_PX) return;
        const first = !drag.moved;
        drag.moved = true;
        if (drag.type === "pan" || drag.type === "draw") {
            view.tx = drag.tx + (e.clientX - drag.sx);
            view.ty = drag.ty + (e.clientY - drag.sy);
            fitMode = false;
            clampView();
            schedule();
            root.classList.add("is-panning");
        } else if (drag.type === "vertex") {
            if (first) pushSnap(drag.before);
            if (tryMoveVertex(drag.i, p.x, p.y)) {
                schedule();
                emitOutline(false);
            } else if (!drag.refused) {
                drag.refused = true;
                warn("윤곽 선이 서로 꼬이면 안 됩니다. 꼭짓점을 다른 곳으로 옮겨 주세요.");
            }
        } else if (drag.type === "bond") {
            if (first) { pushSnap(drag.before); bondToManual(); }
            bond.y0 = drag.y0 + (p.y - drag.py);
            schedule();
            emitBond(false);
        } else if (drag.type === "bond-end") {
            if (first) { pushSnap(drag.before); bondToManual(); }
            moveBondEnd(drag.k, p.y);
            schedule();
            emitBond(false);
        } else if (drag.type === "mark") {
            if (first) pushSnap(drag.before);
            const r = count.runs[drag.run] || [0, count.dir === "h" ? W : H];
            count.marks[drag.i] = round2(innerClamp(alongOf(p), r));
            schedule();
            emitCount(false);
        }
    }, sig);

    function pushSnap(snap) {
        if (!snap) return;
        hist.push(snap);
        if (hist.length > HISTORY_MAX) hist.shift();
        redoStack = [];
    }

    function endDrag(e, cancelled) {
        if (!drag) return;
        const d = drag;
        drag = null;
        root.classList.remove("is-panning");
        if (cancelled) return;
        if (d.type === "draw") {
            if (!d.moved && draw) drawClick(d.p, d.p.sx, d.p.sy);
            return;
        }
        if (d.type === "pan" && !d.moved && d.p) {
            // 누름: 세는 선 가까이면 표식, 아니면 꼭짓점 고르기 풀기
            if (count && count.editable && acrossDistPx(d.p) <= HIT_LINE_PX) {
                addMark(alongOf(d.p));
            } else if (outline && outline.sel !== -1) {
                outline.sel = -1;
                schedule();
            }
        } else if (d.type === "vertex" && (d.moved || d.inserted)) {
            emitOutline(true);
            const pt = outline.pts[d.i];
            if (d.inserted) say("꼭짓점을 넣었습니다. 꼭짓점이 " + outline.pts.length + "개입니다. 되돌리려면 Ctrl+Z.");
            else if (pt) say("꼭짓점 " + (d.i + 1) + ": x " + fmtPx(pt.x) + ", y " + fmtPx(pt.y));
        } else if ((d.type === "bond" || d.type === "bond-end") && d.moved) {
            emitBond(true);
            say("접합선을 옮겼습니다(수동 지정).");
        } else if (d.type === "mark") {
            if (d.moved) {
                count.marks.sort((a, b) => a - b);
                buildCount();
                schedule();
                emitCount(true);
            } else {
                deleteMark(d.i, false);
            }
        }
    }
    viewport.addEventListener("pointerup", (e) => endDrag(e, false), sig);
    viewport.addEventListener("pointercancel", (e) => endDrag(e, true), sig);
    viewport.addEventListener("pointerleave", () => {
        posEl.textContent = "";
        if (draw && draw.src === "mouse" && !drag) { draw.mouse = null; schedule(); }
    }, sig);

    viewport.addEventListener("wheel", (e) => {
        e.preventDefault();
        const unit = e.deltaMode === 1 ? 33 : e.deltaMode === 2 ? 400 : 1;
        const dy = clamp(e.deltaY * unit, -300, 300);
        const f = Math.exp(-dy * (e.ctrlKey ? 0.01 : 0.0018));
        const r = viewport.getBoundingClientRect();
        zoomAt(view.z * f, e.clientX - r.left, e.clientY - r.top);
    }, { passive: false, signal: ac.signal });

    viewport.addEventListener("contextmenu", (e) => {
        if (drag || draw) { e.preventDefault(); return; }
        // 꼭짓점 오른쪽 클릭: 지우기(3개 미만이면 deleteVertex가 막고 알린다).
        const t = e.target.closest ? e.target.closest("[data-role='vertex']") : null;
        if (t && outline && outline.editable) {
            e.preventDefault();
            deleteVertex(Number(t.getAttribute("data-i")));
        }
    }, sig);

    function projectOnEdge(i, p) {
        const n = outline.pts.length;
        const a = outline.pts[i];
        const b = outline.pts[(i + 1) % n];
        const dx = b.x - a.x;
        const dy = b.y - a.y;
        const L = dx * dx + dy * dy || 1;
        const t = clamp(((p.x - a.x) * dx + (p.y - a.y) * dy) / L, 0.05, 0.95);
        return { x: a.x + t * dx, y: a.y + t * dy };
    }

    // ── 키보드 ──
    viewport.addEventListener("keydown", (e) => {
        const t = e.target.closest ? e.target.closest("[data-role]") : null;
        const role = t ? t.getAttribute("data-role") : null;
        const k = e.key;
        const big = e.shiftKey ? 10 : 1;
        const mod = e.ctrlKey || e.metaKey;

        // 보기 위에 띄운 단추는 단추 스스로 키를 처리한다.
        if (e.target.closest && e.target.closest("button, input, select, a")) return;
        if (draw && drawKey(e)) return;
        if (k === " " && !mod && !o.baseOnly) {
            e.preventDefault();
            if (!e.repeat) setOverlaysHidden(true);
            return;
        }
        if (mod && (k === "z" || k === "Z")) {
            e.preventDefault();
            if (e.shiftKey) redo(); else undo();
            return;
        }
        if (mod && (k === "y" || k === "Y")) {
            e.preventDefault();
            redo();
            return;
        }
        if (mod) return;
        if (k === "+" || k === "=") { e.preventDefault(); zoomBy(1.25); return; }
        if (k === "-" || k === "_") { e.preventDefault(); zoomBy(1 / 1.25); return; }
        if (k === "0") { e.preventDefault(); fit(); return; }
        if (k === "9") { e.preventDefault(); fitAll(); return; }
        if (k === "1") { e.preventDefault(); zoomTo(1); return; }
        if (count && (k === "n" || k === "N" || k === "PageDown")) { e.preventDefault(); countStep(1); return; }
        if (count && (k === "p" || k === "P" || k === "PageUp")) { e.preventDefault(); countStep(-1); return; }
        if (k === "Escape" && role) { e.preventDefault(); viewport.focus({ preventScroll: true }); if (outline) outline.sel = -1; schedule(); return; }

        const arrow = k === "ArrowLeft" || k === "ArrowRight" || k === "ArrowUp" || k === "ArrowDown";
        const dx = k === "ArrowLeft" ? -1 : k === "ArrowRight" ? 1 : 0;
        const dy = k === "ArrowUp" ? -1 : k === "ArrowDown" ? 1 : 0;

        if (k === "Enter" && !role && bond && bond.editable && bond.state === "candidate" && bond.onAccept) {
            e.preventDefault();
            acceptBond();
            return;
        }
        if (role === "vertex" && outline && outline.editable) {
            const i = Number(t.getAttribute("data-i"));
            if (arrow) {
                e.preventDefault();
                keyMoveBegin("outline");
                const pt = outline.pts[i];
                if (tryMoveVertex(i, pt.x + dx * big, pt.y + dy * big)) {
                    schedule();
                    emitOutline(false);
                    ensureVisible(outline.pts[i].x, outline.pts[i].y);
                    say("꼭짓점 " + (i + 1) + ": x " + fmtPx(outline.pts[i].x) + ", y " + fmtPx(outline.pts[i].y));
                } else {
                    warn("윤곽 선이 서로 꼬이면 안 됩니다.");
                }
            } else if (k === "Delete" || k === "Backspace") {
                e.preventDefault();
                deleteVertex(i);
            } else if (k === "Insert" || k === "i" || k === "I") {
                e.preventDefault();
                insertVertex(i);
            } else if ((k === "c" || k === "C") && outline.onCuts) {
                e.preventDefault();
                toggleCut(i);
            }
            return;
        }
        if (role === "bond" && bond && bond.editable) {
            if (dy) {
                e.preventDefault();
                keyMoveBegin("bond");
                bondToManual();
                bond.y0 = bond.y0 + dy * big;
                schedule();
                emitBond(false);
                say("접합선: 가운데 y " + fmtPx(bondY((bx0() + bx1()) / 2)));
            } else if (k === "Enter" && bond.state === "candidate") {
                e.preventDefault();
                acceptBond();
            }
            return;
        }
        if (role === "bond-end" && bond && bond.editable) {
            if (dy) {
                e.preventDefault();
                keyMoveBegin("bond");
                bondToManual();
                const kk = Number(t.getAttribute("data-end"));
                const x = kk === 0 ? bx0() : bx1();
                moveBondEnd(kk, bondY(x) + dy * big);
                schedule();
                emitBond(false);
                say("접합선 " + (kk === 0 ? "왼쪽" : "오른쪽") + " 끝: y " + fmtPx(bondY(x)));
            }
            return;
        }
        if (role === "count" && count && count.editable) {
            const along = count.dir === "h" ? dx : dy;
            if (along) {
                e.preventDefault();
                const full = count.dir === "h" ? W : H;
                count.cursor = clamp(Math.round(count.cursor) + along * big, 0, full);
                const cp = countPoint(count.cursor);
                ensureVisible(cp.x, cp.y);
                schedule();
                say("표시 위치 " + fmtPx(count.cursor) + (runOf(count.cursor) < 0 ? " (Cu 구간 밖)" : ""));
            } else if (k === "Enter") {
                e.preventDefault();
                addMark(count.cursor);
            }
            return;
        }
        if (role === "mark" && count && count.editable) {
            const i = Number(t.getAttribute("data-i"));
            const along = count.dir === "h" ? dx : dy;
            if (along) {
                e.preventDefault();
                keyMoveBegin("count");
                const r = count.runs[runOf(count.marks[i])] || [0, count.dir === "h" ? W : H];
                count.marks[i] = round2(innerClamp(count.marks[i] + along * big, r));
                const cp = countPoint(count.marks[i]);
                ensureVisible(cp.x, cp.y);
                schedule();
                emitCount(false);
                say("표식 " + (i + 1) + ": " + fmtPx(count.marks[i]));
            } else if (k === "Delete" || k === "Backspace") {
                e.preventDefault();
                deleteMark(i, true);
            }
            return;
        }
        if (arrow && e.target === viewport) {
            e.preventDefault();
            const step = e.shiftKey ? 200 : 40;
            panBy(-dx * step, -dy * step);
        }
    }, sig);
    viewport.addEventListener("keyup", (e) => {
        if (e.key === " ") setOverlaysHidden(false);
    }, sig);
    viewport.addEventListener("focusout", (e) => {
        if (!viewport.contains(e.relatedTarget)) setOverlaysHidden(false);
    }, sig);

    // ── 겹침 숨기기 ──
    let bare = false;
    function setOverlaysHidden(v) {
        if (bare === !!v) return;
        bare = !!v;
        root.classList.toggle("is-bare", bare);
    }

    // ── 범례 ──
    function swatch(cls, kind) {
        const sv = s("svg", { class: "ui-swatch", viewBox: "0 0 32 14", width: "32", height: "14", "aria-hidden": "true" });
        if (kind === "dot") {
            sv.append(s("line", { class: "v-mark-tick-under", x1: 16, y1: 1, x2: 16, y2: 13 }), s("line", { class: "v-mark-tick", x1: 16, y1: 1, x2: 16, y2: 13 }), s("circle", { class: "v-mark-dot", cx: 16, cy: 7, r: 4 }));
        } else if (kind === "fill") {
            sv.append(s("rect", { class: cls, x: 2, y: 2, width: 28, height: 10, rx: 2 }));
        } else {
            if (cls !== "v-auto" && cls !== "v-test" && cls !== "v-count-gap") sv.appendChild(s("line", { class: cls.split(" ")[0] + "-under", x1: 2, y1: 7, x2: 30, y2: 7 }));
            sv.appendChild(s("line", { class: cls, x1: 2, y1: 7, x2: 30, y2: 7 }));
        }
        return sv;
    }
    function rebuildLegend() {
        if (!o.legend) return;
        clear(legendEl);
        for (const L of layers.values()) {
            const id = uid("lay");
            const chk = h("input", { type: "checkbox", id, checked: L.visible });
            chk.addEventListener("change", () => setLayer(L.id, { visible: chk.checked }), sig);
            const op = h("input", {
                type: "range", class: "ui-range ui-range--mini", min: "0.1", max: "1", step: "0.05", value: String(L.opacity),
                "aria-label": L.label + " 진하기"
            });
            op.addEventListener("input", () => setLayer(L.id, { opacity: Number(op.value) }), sig);
            legendEl.appendChild(h("li", { class: "ui-legend-item ui-legend-item--layer" },
                h("label", { htmlFor: id, class: "ui-legend-check" }, chk, swatch("ui-swatch-fill ui-swatch-fill--" + (L.kind || "boundary"), "fill"), h("span", { text: L.label })),
                h("span", { class: "ui-legend-op" }, h("span", { class: "ui-legend-op-label", "aria-hidden": "true", text: "진하기" }), op)));
        }
        const add = (cls, label, kind) => legendEl.appendChild(h("li", { class: "ui-legend-item" }, swatch(cls, kind), h("span", { text: label })));
        if (outline && outline.pts && outline.pts.length) add("v-outline", outline.label || "pad 윤곽" + (outline.editable ? "(꼭짓점 끌기, ＋로 넣기, 오른쪽 클릭으로 지우기)" : ""));
        if (outline && outline.cuts && outline.cuts.some(Boolean)) add("v-cut", "Cu 내부를 자른 변");
        if (outline && outline.auto && outline.auto.length) add("v-auto", "자동 윤곽(고치기 전)");
        if (bond) {
            add("v-bond is-" + bond.state, "접합선: " + (BOND_LABELS[bond.state] || BOND_LABELS.auto));
        }
        if (tests && tests.length) add("v-test", "시험선");
        if (count) {
            add("v-count", "세는 시험선(Cu 구간)");
            add("v-count-gap", "Cu 밖(세지 않음)");
            add("", "표식(경계)", "dot");
        }
        if (markers && markers.length) add("v-measure-line", markers[0].legend || "잰 위치");
        legendEl.hidden = !legendEl.children.length;
    }

    // ── 영상 ──
    async function loadUrl(src) {
        if (src instanceof Blob) {
            const u = URL.createObjectURL(src);
            ownedUrls.add(u);
            return u;
        }
        const str = String(src);
        if (o.loadBlob && !/^(blob:|data:)/.test(str)) {
            const blob = await o.loadBlob(str);
            const u = URL.createObjectURL(blob);
            ownedUrls.add(u);
            return u;
        }
        return str;
    }
    function release(url) {
        if (url && ownedUrls.has(url)) {
            URL.revokeObjectURL(url);
            ownedUrls.delete(url);
        }
    }
    function sizeImg(img) {
        img.style.width = W + "px";
        img.style.height = H + "px";
    }
    function showMsg(text, isError) {
        msgEl.textContent = text || "";
        msgEl.hidden = !text;
        msgEl.classList.toggle("is-error", !!isError);
    }

    /**
     * 바탕 영상을 넣는다.
     * @param {string|Blob} src 주소(opts.loadBlob이 있으면 /api/ 주소도 됨)나 Blob
     * @param {{ratio?: number, alt?: string, keepView?: boolean}} [so] ratio = 영상 화소 / 원본 화소(기본 1).
     *        keepView: true면 원본 크기가 같을 때 지금 배율·위치를 그대로 둔다(같은 이미지의 원본·잡음 제거 뒤 전환 등).
     */
    async function setBase(src, so) {
        const opt = so || {};
        baseRatio = opt.ratio > 0 ? opt.ratio : 1;
        const keep = !!opt.keepView && !opt.resetSize && W > 0 && H > 0 && !!baseImg.dataset.url;
        if (!keep) showMsg("영상을 불러오는 중입니다…");
        const old = baseImg.dataset.url;
        try {
            const url = await loadUrl(src);
            baseImg.src = url;
            baseImg.dataset.url = url;
            await baseImg.decode();
            if (destroyed) return;
            if (old && old !== url) release(old);
            if (!W || !H || opt.resetSize) {
                W = Math.round(baseImg.naturalWidth / baseRatio);
                H = Math.round(baseImg.naturalHeight / baseRatio);
            }
            // 새 영상: 다음에 받는 윤곽에 한 번 다시 맞춘다(앞 영상의 윤곽이 남아 있을 수 있다).
            if (!keep) fittedToOutline = false;
            baseImg.alt = opt.alt || "";
            sizeImg(baseImg);
            for (const L of layers.values()) sizeImg(L.img);
            showMsg("");
            if (keep) schedule();
            else fit();
        } catch (err) {
            showMsg("영상을 불러오지 못했습니다. " + (err && err.message ? err.message : ""), true);
            throw err;
        }
    }

    /**
     * 겹침 영상(투명 PNG)을 더한다. 같은 id가 있으면 바꾼다.
     * @param {string} id
     * @param {object} lo { src, label, opacity=1, visible=true, kind: "boundary"|"mask"|"other", ratio, halo=true }
     */
    async function addLayer(id, lo) {
        let L = layers.get(id);
        if (!L) {
            const img = h("img", { class: ["ui-viewer-layer", "ui-viewer-layer--" + (lo.kind || "boundary"), lo.halo !== false && "has-halo"], alt: "", draggable: false });
            L = { id, img, label: lo.label || id, visible: lo.visible !== false, opacity: lo.opacity === undefined ? 1 : lo.opacity, kind: lo.kind || "boundary", url: null };
            layers.set(id, L);
            layerBox.appendChild(img);
        } else {
            L.label = lo.label || L.label;
            if (lo.visible !== undefined) L.visible = lo.visible;
            if (lo.opacity !== undefined) L.opacity = lo.opacity;
        }
        const url = await loadUrl(lo.src);
        L.img.src = url;
        try { await L.img.decode(); } catch (e) { /* 깨진 겹침은 안 보일 뿐 보기 전체를 막지 않는다 */ }
        if (L.url && L.url !== url) release(L.url);
        L.url = url;
        sizeImg(L.img);
        applyLayer(L);
        rebuildLegend();
    }
    function applyLayer(L) {
        L.img.hidden = !L.visible;
        L.img.style.opacity = String(L.opacity);
    }
    function setLayer(id, lo) {
        const L = layers.get(id);
        if (!L) return;
        if (lo.visible !== undefined) L.visible = !!lo.visible;
        if (lo.opacity !== undefined) L.opacity = clamp(Number(lo.opacity), 0, 1);
        applyLayer(L);
        if (lo.visible !== undefined) {
            const chk = legendEl.querySelectorAll(".ui-legend-item--layer input[type=checkbox]")[Array.from(layers.keys()).indexOf(id)];
            if (chk) chk.checked = L.visible;
        }
    }
    function removeLayer(id) {
        const L = layers.get(id);
        if (!L) return;
        L.img.remove();
        release(L.url);
        layers.delete(id);
        rebuildLegend();
    }

    // ── 공개 함수(벡터) ──
    /**
     * pad 윤곽.
     * @param {object|null} so { points: [{x,y}], auto: [{x,y}] (고치기 전 자동 윤곽, 옅은 점선), editable, label,
     *                          cuts: [변 번호] ('Cu 내부를 자른 변'),
     *                          onChange(points) 움직일 때마다, onCommit(points, cuts) 끌기를 마쳤을 때·넣기·지우기·되돌리기,
     *                          onCuts(cuts) 모양은 그대로이고 'Cu 내부를 자른 변'만 바뀌었을 때(주어야 고를 수 있다) }
     */
    function setOutline(so) {
        if (!so || !so.keepHistory) hist = hist.filter((x) => x.kind !== "outline");
        if (!so || !so.points) {
            outline = null;
        } else {
            outline = {
                pts: so.points.map((p) => ({ x: Number(p.x), y: Number(p.y) })),
                cuts: so.points.map((p, i) => Array.isArray(so.cuts) && so.cuts.indexOf(i) >= 0),
                auto: so.auto ? so.auto.map((p) => ({ x: Number(p.x), y: Number(p.y) })) : null,
                editable: !!so.editable, onChange: so.onChange, onCommit: so.onCommit, onCuts: so.onCuts, label: so.label, sel: -1
            };
        }
        buildAuto();
        buildOutline();
        rebuildLegend();
        // 영상을 연 뒤 처음 받은 윤곽에 한 번 맞춘다(고치는 도중에는 화면을 움직이지 않는다).
        if (outline && fitMode && !fittedToOutline && W && H) {
            fittedToOutline = true;
            fit();
            return;
        }
        schedule();
    }
    /**
     * 접합선.
     * @param {object|null} so { y0, slope, x0=0, x1=W (그릴 가로 범위), state: "auto"|"candidate"|"confirmed"|"manual"|"guide",
     *                          editable, onChange(v), onCommit(v), onAccept() → Promise<boolean>, onRevert(), acceptLabel }
     *        v = { y0, slope, state }. 끌거나 화살표로 옮기면 state가 "manual"이 되고 onCommit을 부른다.
     *        onAccept: 후보를 그대로 쓰기로 확인(선은 그대로). onRevert: 옮기기 전의 자동 선으로 되돌림.
     */
    function setBond(so) {
        if (!so || !so.keepHistory) hist = hist.filter((x) => x.kind !== "bond");
        if (!so) {
            bond = null;
        } else {
            bond = {
                y0: Number(so.y0) || 0, slope: Number(so.slope) || 0,
                x0: so.x0 === undefined || so.x0 === null ? null : Number(so.x0), x1: so.x1 === undefined || so.x1 === null ? null : Number(so.x1),
                state: so.state || "auto", editable: !!so.editable,
                onChange: so.onChange, onCommit: so.onCommit, onAccept: so.onAccept, onRevert: so.onRevert,
                acceptLabel: so.acceptLabel, accepting: false
            };
        }
        buildBond();
        rebuildLegend();
        schedule();
    }
    /** 시험선 전체(옅게). list = [{ dir: "h"|"v", pos, runs?: [[a,b]] }] 또는 null. */
    function setTestLines(list) {
        tests = list && list.length ? list.map((x) => ({ dir: x.dir === "v" ? "v" : "h", pos: Number(x.pos), runs: x.runs || null })) : null;
        buildTests();
        rebuildLegend();
        schedule();
    }
    /**
     * 지금 셀 시험선 하나(수동 세기).
     * @param {object|null} so { dir: "h"|"v", pos, runs: [[a,b]] (Cu 구간), marks: [좌표], editable=true,
     *                          onChange(marks) (정렬된 좌표 목록, 길이 = 표식 수), onCommit(marks), follow (true면 첫 구간으로 확대), followZoom=2 }
     */
    function setCount(so) {
        if (!so || !so.keepHistory) hist = hist.filter((x) => x.kind !== "count");
        if (!so) {
            count = null;
        } else {
            const runs = (so.runs && so.runs.length ? so.runs : [[0, so.dir === "v" ? H : W]]).map((r) => [Number(r[0]), Number(r[1])]);
            count = {
                dir: so.dir === "v" ? "v" : "h", pos: Number(so.pos), runs,
                marks: (so.marks || []).map(Number).filter(Number.isFinite).sort((a, b) => a - b),
                editable: so.editable !== false, onChange: so.onChange, onCommit: so.onCommit,
                cursor: runs[0][0], seg: null, followZoom: so.followZoom || 2
            };
        }
        buildCount();
        rebuildLegend();
        schedule();
        if (count && so.follow) countStep(1);
    }
    /** 잰 위치 표식(예: CD 폭을 잰 높이). list = [{ x1, y1, x2, y2, label } | { x, y, label }] 또는 null. 첫 항목의 legend가 범례 글자. */
    function setMarkers(list) {
        markers = list && list.length ? list.slice() : null;
        buildMarkers();
        rebuildLegend();
        schedule();
    }

    // 창 크기가 바뀌면 다시 맞춘다(맞춤 상태였으면 맞춤 유지).
    const ro = new ResizeObserver(() => {
        const cx = vw ? (vw / 2 - view.tx) / view.z : 0;
        const cy = vh ? (vh / 2 - view.ty) / view.z : 0;
        measure();
        if (fitMode) fit();
        else { view.tx = vw / 2 - cx * view.z; view.ty = vh / 2 - cy * view.z; clampView(); schedule(); }
    });
    ro.observe(viewport);
    measure();
    if (W && H) fit();
    rebuildLegend();

    return {
        el: root,
        viewport,
        setBase,
        /** 원본 화소 크기를 바꾼다(바탕 영상 없이 벡터만 그릴 때 등). */
        setSize(w, hh) { W = Math.max(0, w | 0); H = Math.max(0, hh | 0); sizeImg(baseImg); for (const L of layers.values()) sizeImg(L.img); fit(); },
        size: () => ({ width: W, height: H }),
        addLayer, setLayer, removeLayer,
        layers: () => Array.from(layers.values()).map((L) => ({ id: L.id, label: L.label, visible: L.visible, opacity: L.opacity })),
        setOutline,
        setCutPick,
        getOutline: () => (outline ? outline.pts.map((p) => ({ x: p.x, y: p.y })) : null),
        setBond,
        getBond: () => (bond ? { y0: round3(bond.y0), slope: round6(bond.slope), state: bond.state } : null),
        acceptBond,
        flushEdits,
        /** 끌고 있거나 아직 보내지 않은 옮기기가 있는지. */
        isEditing: () => !!drag || !!kbTimer,
        setTestLines,
        setCount,
        getMarks: () => (count ? sortedMarks() : null),
        countStep,
        setMarkers,
        fit, fitAll, zoomTo, zoomBy, centerOn,
        getView: () => ({ z: view.z, tx: view.tx, ty: view.ty }),
        setOverlaysHidden,
        startPolygonDraw,
        cancelPolygonDraw,
        isDrawingPolygon: () => !!draw,
        undo, redo,
        canUndo: () => hist.length > 0,
        say,
        focus: () => viewport.focus({ preventScroll: true }),
        destroy() {
            destroyed = true;
            draw = null;
            if (raf) cancelAnimationFrame(raf);
            if (kbTimer) clearTimeout(kbTimer);
            ac.abort();
            ro.disconnect();
            for (const u of Array.from(ownedUrls)) URL.revokeObjectURL(u);
            ownedUrls.clear();
            root.remove();
        }
    };
}

/** 범례만 따로 쓸 때(보고서 미리보기 등): items = [{ cls: "v-outline", label }]. */
export function legend(items) {
    const ul = h("ul", { class: "ui-legend" });
    for (const it of items) {
        const sv = s("svg", { class: "ui-swatch", viewBox: "0 0 32 14", width: "32", height: "14", "aria-hidden": "true" });
        sv.appendChild(s("line", { class: it.cls, x1: 2, y1: 7, x2: 30, y2: 7 }));
        ul.appendChild(h("li", { class: "ui-legend-item" }, sv, h("span", { text: it.label })));
    }
    return ul;
}

// ── 기하 ──

/** 다각형이 잘못됐는지: 꼭짓점 3개 미만, 겹친 꼭짓점, 이웃하지 않은 변끼리 만남(자기 교차). */
export function polygonInvalid(pts) {
    const n = pts.length;
    if (n < 3) return true;
    for (let i = 0; i < n; i++) {
        for (let j = i + 1; j < n; j++) {
            if (Math.abs(pts[i].x - pts[j].x) < 0.5 && Math.abs(pts[i].y - pts[j].y) < 0.5) return true;
        }
    }
    for (let i = 0; i < n; i++) {
        const a = pts[i];
        const b = pts[(i + 1) % n];
        for (let j = i + 1; j < n; j++) {
            if (j === i || (j + 1) % n === i || (i + 1) % n === j) continue; // 이웃한 변
            const c = pts[j];
            const d = pts[(j + 1) % n];
            if (segmentsIntersect(a, b, c, d)) return true;
        }
    }
    return false;
}

/** 다각형 넓이(부호 있음, 신발끈 공식). */
export function polygonArea(pts) {
    let a = 0;
    for (let i = 0, n = pts.length; i < n; i++) {
        const p = pts[i];
        const q = pts[(i + 1) % n];
        a += p.x * q.y - q.x * p.y;
    }
    return a / 2;
}

function orient(a, b, c) {
    const v = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
    return Math.abs(v) < 1e-9 ? 0 : v > 0 ? 1 : -1;
}
function onSeg(a, b, c) {
    return Math.min(a.x, b.x) - 1e-9 <= c.x && c.x <= Math.max(a.x, b.x) + 1e-9 && Math.min(a.y, b.y) - 1e-9 <= c.y && c.y <= Math.max(a.y, b.y) + 1e-9;
}
/** 두 선분이 만나는지(끝점이 닿거나 겹쳐도 만난 것으로 본다). */
export function segmentsIntersect(a, b, c, d) {
    const o1 = orient(a, b, c);
    const o2 = orient(a, b, d);
    const o3 = orient(c, d, a);
    const o4 = orient(c, d, b);
    if (o1 !== o2 && o3 !== o4) return true;
    if (o1 === 0 && onSeg(a, b, c)) return true;
    if (o2 === 0 && onSeg(a, b, d)) return true;
    if (o3 === 0 && onSeg(c, d, a)) return true;
    if (o4 === 0 && onSeg(c, d, b)) return true;
    return false;
}

function r1(v) {
    return Math.round(v * 10) / 10;
}
function round2(v) {
    return Math.round(v * 100) / 100;
}
function round3(v) {
    return Math.round(v * 1000) / 1000;
}
function round6(v) {
    return Math.round(v * 1e6) / 1e6;
}
function fmtPx(v) {
    return (Math.round(v * 10) / 10).toFixed(1);
}
function formatZoom(z) {
    const p = z * 100;
    return (p >= 100 ? Math.round(p) : p >= 10 ? Math.round(p) : Math.round(p * 10) / 10) + "%";
}
