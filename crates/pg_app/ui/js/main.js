// 뼈대: 세션 보기를 읽어 단계 표시·상태 줄을 그리고, 화면 모듈을 붙이고(mount) 뗀다(unmount).
//
// 화면 모듈 계약(ui/js/screens/<이름>.js)
//   export function mount(container, ctx)   // container는 빈 <div class="screen screen-<이름>">. Promise를 돌려줘도 된다
//   export function unmount()               // 걸어 둔 타이머·구독·보기 부품을 모두 정리한다
//   export const title = "화면 제목"          // (선택) 창 제목
//   export const help = [{ title, items: ["문장", ...] }]   // (선택) 도움말 칸에 보일 이 화면 설명
//   export function canLeave()              // (선택) false나 Promise<false>면 다른 화면으로 가지 않는다
// ctx = { api, store, ui, go(name, params), screen, params, subscribe(fn), onCleanup(fn), setBusy(text|null) }
//   - subscribe(fn): store.subscribe와 같지만 unmount 때 저절로 떼어진다. fn(view, nav)
//   - onCleanup(fn): unmount 뒤에 불린다
//   - go(name, params): 단계 화면(input·roi·results·report)으로. 갈 수 없는 단계면 이유를 알리고 false.
//     [‹ 이전]으로 가면 params.back = true다(앞 단계 화면이 서버 단계를 바로 되돌린다).

import { h, clear } from "./lib/dom.js";
import { icon } from "./lib/icons.js";
import { createApi, readToken, readVersion, PATHS, errorText } from "./lib/api.js";
import { createStore, STEPS } from "./lib/store.js";
import { mountDiagnostics } from "./lib/diagnostics.js";
import { stepIndicator } from "./lib/steps.js";
import { progressBar } from "./lib/progress.js";
import { toast } from "./lib/toast.js";
import { dialog } from "./lib/dialog.js";
import { emptyState } from "./lib/empty.js";
import { ui } from "./lib/ui.js";

const STEP_IDS = STEPS.map((x) => x.id);
const SCREENS = STEP_IDS;
const loadedCss = new Set();

const els = {
    version: document.getElementById("app-version"),
    help: document.getElementById("app-help"),
    quit: document.getElementById("app-quit"),
    steps: document.getElementById("app-steps"),
    banner: document.getElementById("app-banner"),
    screen: document.getElementById("screen"),
    job: document.getElementById("app-job"),
    conn: document.getElementById("app-conn")
};

// ── API와 저장소 ──
const token = readToken();
const api = createApi({ token, onOffline: () => showOffline() });
const store = createStore(api);
mountDiagnostics(api);

// ── 머리 ──
setVersion(readVersion());
function setVersion(v) {
    els.version.textContent = v ? "v" + v : "";
}

const steps = stepIndicator({ onSelect: (id) => go(id), onBack: (id) => go(id, { back: true }) });
els.steps.appendChild(steps.el);

const jobBar = progressBar({ label: "진행", size: "small" });
const jobLabel = h("span", { text: "처리 중" });
els.job.append(h("span", { class: "app-status-job-label" }, icon("clock"), jobLabel), jobBar.el);

// 아래 상태 줄 높이를 --sticky-end(base.css)에 넣는다. Tab으로 옮긴 초점과 scrollIntoView한 단추가 상태 줄에 가려지지 않는다.
// 진행 막대가 나타나거나 창이 좁아져 줄이 접히면 높이가 바뀌므로 크기를 지켜본다.
const statusBar = document.getElementById("app-status");
new ResizeObserver(() => {
    document.documentElement.style.setProperty("--sticky-end", statusBar.offsetHeight + 8 + "px");
}).observe(statusBar);

// ── 화면 붙이고 떼기 ──
let current = null; // { name, mod, container, cleanups: [] }
let quitting = false;
let navToken = 0;
let bootDone = false;

function screenFromHash() {
    const m = /^#\/?([a-z]+)/.exec(location.hash || "");
    return m && SCREENS.includes(m[1]) ? m[1] : null;
}

function stepState(name) {
    return store.nav().steps.find((x) => x.id === name) || null;
}

/** 화면으로 간다. 갈 수 없는 단계면 이유를 알리고 false. */
async function go(name, p) {
    if (!SCREENS.includes(name)) return false;
    const st = stepState(name);
    if (st && st.state === "locked") {
        toast.info(st.no + " " + st.label + ": " + (st.reason || "아직 갈 수 없습니다."));
        return false;
    }
    if (current && current.name === name && !p) return true;
    if (current && current.mod && typeof current.mod.canLeave === "function") {
        let ok = true;
        try { ok = await current.mod.canLeave(); } catch (e) { ok = true; }
        if (ok === false) return false;
    }
    const target = "#/" + name;
    if (location.hash !== target) history.pushState(null, "", target);
    await show(name, p || null);
    return true;
}

async function show(name, p) {
    const my = ++navToken;
    toast.clearErrors();
    await teardown();
    if (my !== navToken) return;
    const container = h("div", { class: ["screen", "screen-" + name], dataset: { screen: name } });
    clear(els.screen);
    els.screen.appendChild(container);
    current = { name, mod: null, container, cleanups: [] };
    paintNav();
    let mod;
    try {
        await loadCss(name);
        mod = await import("./screens/" + name + ".js");
    } catch (err) {
        if (my !== navToken) return;
        container.appendChild(emptyState({
            icon: "error", tone: "error", title: "화면을 불러오지 못했습니다",
            body: [errorText(err)],
            actions: [ui.button("다시 해 보기", () => show(name, p), { kind: "primary" })]
        }));
        return;
    }
    if (my !== navToken) return;
    current.mod = mod;
    document.title = (mod.title ? mod.title + " · " : "") + "Cu pad grain size 분석";
    const cur = current;
    const ctx = {
        api, store, ui, go, screen: name, params: p,
        subscribe(fn) {
            const off = store.subscribe(fn);
            cur.cleanups.push(off);
            return off;
        },
        onCleanup(fn) { cur.cleanups.push(fn); },
        setBusy(text) { setScreenBusy(container, text); }
    };
    try {
        await mod.mount(container, ctx);
    } catch (err) {
        console.error(err);
        container.appendChild(emptyState({
            icon: "error", tone: "error", title: "화면을 여는 중 오류가 났습니다",
            body: [errorText(err), "계속되면 [끝내기] 뒤 프로그램을 다시 실행하세요."],
            actions: [ui.button("다시 열기", () => show(name, p), { kind: "primary" })]
        }));
    }
    if (bootDone) els.screen.focus({ preventScroll: true });
}

async function teardown() {
    const c = current;
    current = null;
    if (!c) return;
    try {
        if (c.mod && typeof c.mod.unmount === "function") await c.mod.unmount();
    } catch (err) {
        console.error("unmount 오류", err);
    }
    for (const fn of c.cleanups.reverse()) {
        try { fn(); } catch (e) { console.error(e); }
    }
    c.container.remove();
}

function loadCss(name) {
    const href = "css/screens/" + name + ".css";
    if (loadedCss.has(href)) return Promise.resolve();
    loadedCss.add(href);
    return new Promise((resolve) => {
        const link = h("link", { rel: "stylesheet", href });
        link.addEventListener("load", () => resolve());
        link.addEventListener("error", () => resolve()); // 화면 CSS가 없어도 화면은 연다
        document.head.appendChild(link);
    });
}

function setScreenBusy(container, text) {
    let b = container.querySelector(":scope > .screen-busy");
    if (!text) { if (b) b.remove(); container.removeAttribute("aria-busy"); return; }
    if (!b) {
        b = h("div", { class: "screen-busy", role: "status" }, h("span", { class: "ui-spinner", "aria-hidden": "true" }), h("span", { class: "screen-busy-text" }));
        container.prepend(b);
    }
    b.querySelector(".screen-busy-text").textContent = text;
    container.setAttribute("aria-busy", "true");
}

window.addEventListener("popstate", async () => {
    const name = screenFromHash() || store.nav().stage;
    if (current && current.name === name) return;
    const st = stepState(name);
    if (st && st.state === "locked") {
        history.replaceState(null, "", "#/" + (current ? current.name : store.nav().stage));
        toast.info(st.label + ": " + st.reason);
        return;
    }
    if(current?.mod?.canLeave && !await current.mod.canLeave()){
        history.replaceState(null,"","#/"+current.name);
        return;
    }
    show(name, null);
});

// ── 단계 표시·상태 줄 ──

/** [‹ 이전] 단추가 갈 곳: 바로 앞 단계. 보고서에서는 결과. */
function backTargetOf(viewing) {
    const i = STEP_IDS.indexOf(viewing);
    if (i <= 0) return null;
    const id = STEP_IDS[i - 1];
    const st = stepState(id);
    if (st && st.state === "locked") return null;
    const full = STEPS.find((x) => x.id === id);
    return { id, label: full.label, title: full.no + " " + full.label + "(으)로 돌아갑니다" };
}

function paintNav() {
    const nav = store.nav();
    const viewing = current ? current.name : nav.stage;
    steps.update(nav.steps, STEP_IDS.includes(viewing) ? viewing : null);
    steps.setBack(backTargetOf(viewing));
    if (nav.version) setVersion(nav.version);
    const j = nav.jobs;
    if (j.running) {
        els.job.hidden = false;
        jobLabel.textContent = nav.serverStage === "results" ? "분석 중" : "처리 중";
        if (j.total > 0) {
            jobBar.setMax(j.total);
            jobBar.set(j.done, j.text);
        } else {
            jobBar.indeterminate(j.text);
        }
    } else {
        els.job.hidden = true;
    }
}

store.subscribe(() => {
    paintNav();
    // 지금 보는 단계가 잠기면(예: 1 입력으로 되돌림) 서버가 말한 단계로 옮긴다.
    if (current && STEP_IDS.includes(current.name)) {
        const st = stepState(current.name);
        if (st && st.state === "locked") go(store.nav().stage);
    }
});

store.onStatus((status, err) => {
    if (status === "offline") showOffline();
    else if (status === "ok") hideOffline();
    else if (status === "error" && err) els.conn.textContent = errorText(err);
});

let offlineShown = false;
function showOffline() {
    if (offlineShown || quitting) return;
    offlineShown = true;
    els.conn.textContent = "연결 끊김 · 다시 연결하는 중";
    els.conn.classList.add("is-error");
    els.banner.hidden = false;
    els.banner.className = "app-banner app-banner--error";
    clear(els.banner);
    els.banner.append(icon("error"), h("span", { text: "프로그램과 연결이 끊겼습니다. cu-pad-grain.exe가 켜져 있는지 확인하세요. 다시 켰다면 새로 열린 창을 쓰세요(이전 결과는 사라졌습니다)." }));
}
function hideOffline() {
    if (!offlineShown) return;
    offlineShown = false;
    els.conn.textContent = "";
    els.conn.classList.remove("is-error");
    els.banner.hidden = true;
    toast.success("프로그램과 다시 연결했습니다.");
}

// ── 도움말 ──
const GENERAL_HELP = [
    {
        title: "순서",
        items: [
            "1 입력에서 TIFF 파일이나 조건별 폴더를 넣고 시편을 고릅니다. CASE 2는 단면 관찰각과 장비의 높이 보정 여부를 확인합니다.",
            "2 ROI 확인: 프로그램이 찾은 분석 영역(ROI)을 봅니다. 틀린 이미지만 눌러 고치고 [분석 시작]을 누릅니다.",
            "3 결과에서 평균 절편 길이, ASTM 번호, 개수 평균과 면적 가중 ECD를 확인합니다. 조건 차이 요약에서 비교 지표를 바꿀 수 있습니다.",
            "4 보고서: 제목을 정하고 HTML이나 Excel로 저장합니다."
        ]
    },
    {
        title: "큰 그림 조작",
        items: [
            "휠 또는 +/-: 확대·축소. 0: 맞춤. 끌기: 이동. 스페이스 누르는 동안: 겹친 선 숨김.",
            "ROI 꼭짓점 끌기: 옮김. 변 가운데 ＋: 꼭짓점 넣기. 꼭짓점 오른쪽 클릭: 지우기. Ctrl+Z: 되돌리기."
        ]
    },
    {
        title: "자료",
        items: [
            "이 PC(127.0.0.1) 안에서만 동작합니다. 이미지는 밖으로 나가지 않습니다.",
            "올린 이미지와 결과는 메모리에만 있어 끝내면 사라집니다. 보고서를 저장한 뒤 끝내세요."
        ]
    }
];

els.help.addEventListener("click", () => {
    const sections = [];
    const screenHelp = current && current.mod && Array.isArray(current.mod.help) ? current.mod.help : [];
    for (const sec of screenHelp.concat(GENERAL_HELP)) {
        sections.push(h("section", { class: "app-help-sec" },
            h("h3", { text: sec.title }),
            h("ul", {}, (sec.items || []).map((t) => h("li", { text: t })))));
    }
    dialog.open({ title: "도움말", body: sections, size: "sheet" });
});

// ── 끝내기 ──
els.quit.addEventListener("click", async () => {
    const ok = await dialog.confirm({
        title: "프로그램을 끝낼까요?",
        message: "올린 이미지와 결과가 모두 사라집니다. "+(store.get()?.review_count ? "보고서와 대조 기록 JSON을" : "보고서를")+" 저장했는지 확인하세요.",
        okText: "끝내기", cancelText: "계속 쓰기", danger: true
    });
    if (!ok) return;
    quitting = true;
    els.quit.disabled = true;
    try {
        await api.post(PATHS.quit, {});
    } catch (err) {
        quitting = false;
        els.quit.disabled = false;
        toast.error("끝내지 못했습니다. 프로그램의 검은 창을 직접 닫아 주세요. (" + errorText(err) + ")");
        return;
    }
    store.stop();
    await teardown();
    clear(els.screen);
    els.steps.hidden = true;
    els.job.hidden = true;
    els.banner.hidden = true;
    els.screen.appendChild(emptyState({
        icon: "power", title: "프로그램을 끝냈습니다",
        body: ["이 탭을 닫아 주세요. 다시 쓰려면 cu-pad-grain.exe를 다시 실행합니다."]
    }));
    document.title = "끝냄 · Cu pad grain size 분석";
    els.quit.textContent = "끝냄";
});

// 창 아무 데나 파일을 떨어뜨려도 브라우저가 그 파일을 열어 화면이 바뀌지 않게 막는다(받는 곳은 dropZone 부품).
window.addEventListener("dragover", (e) => { if (e.dataTransfer && Array.from(e.dataTransfer.types || []).includes("Files")) e.preventDefault(); });
window.addEventListener("drop", (e) => { if (e.dataTransfer && Array.from(e.dataTransfer.types || []).includes("Files")) e.preventDefault(); });

// ── 시작 ──
async function boot() {
    if (!token) {
        clear(els.screen);
        els.screen.appendChild(emptyState({
            icon: "info", title: "프로그램이 연 창에서 써 주세요",
            body: ["이 화면은 cu-pad-grain.exe를 실행하면 저절로 열립니다. 이 파일을 직접 열면 동작하지 않습니다."]
        }));
        return;
    }
    try {
        await store.refresh();
    } catch (err) {
        clear(els.screen);
        els.screen.appendChild(emptyState({
            icon: "error", tone: "error", title: "프로그램에 연결하지 못했습니다",
            body: [errorText(err)],
            actions: [ui.button("다시 연결", () => { location.reload(); }, { kind: "primary" })]
        }));
        return;
    }
    const want = screenFromHash();
    const nav = store.nav();
    const st = want ? stepState(want) : null;
    const first = want && (!st || st.state !== "locked") ? want : nav.stage;
    history.replaceState(null, "", "#/" + first);
    await show(first, null);
    bootDone = true;
}
boot();
