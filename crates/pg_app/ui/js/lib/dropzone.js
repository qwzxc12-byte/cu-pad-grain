// 끌어다 놓는 영역: 파일·폴더를 받아 { file, path } 목록으로 넘긴다.
//
// const dz = dropZone({
//   onFiles({ files, skipped }) { ... },   // files: [{ file: File, path: "조건A/sub/die1.tif" }] (경로 순으로 정렬)
//   accept: [".tif", ".tiff", ".png", ".jpg", ".jpeg"],
//   title: "TIFF·PNG·JPG 파일이나 폴더를 끌어 놓으세요"
// });
//
// - 폴더를 놓으면 webkitGetAsEntry로 안을 끝까지 읽어 상대 경로를 만든다(하위 폴더 포함).
// - [폴더 고르기] 단추는 <input webkitdirectory>를 쓴다(webkitRelativePath가 상대 경로다).
// - 결과 순서는 경로 글자 순으로 고정한다(놓은 순서나 브라우저가 읽은 순서와 상관없게).
// - 받지 않는 확장자의 파일은 files에 넣지 않고 skipped에 경로만 담는다.

import { h } from "./dom.js";
import { icon } from "./icons.js";

/** 한 번에 받는 파일 수 상한(실수로 큰 폴더를 놓았을 때 화면이 멈추지 않게). */
export const MAX_FILES = 2000;

/** 기본으로 받는 확장자: TIFF와, 장비 정보 없이 올리는 PNG·JPEG(서버는 앞 바이트로 형식을 다시 가린다). */
export const DEFAULT_ACCEPT = [".tif", ".tiff", ".png", ".jpg", ".jpeg"];

/**
 * @param {object} o
 * @param {(r: {files: Array<{file: File, path: string}>, skipped: string[], truncated: boolean}) => void} o.onFiles
 * @param {string[]} [o.accept] 받을 확장자(소문자, 점 포함). 기본 DEFAULT_ACCEPT
 * @param {string} [o.title]
 * @param {string} [o.hint]
 * @param {boolean} [o.folders=true] 폴더 고르기 단추를 보일지
 * @param {boolean} [o.compact]
 */
export function dropZone(o) {
    const accept = (o.accept || DEFAULT_ACCEPT).map((x) => x.toLowerCase());
    const fileInput = h("input", { type: "file", multiple: true, accept: accept.join(","), class: "u-sr-only", tabIndex: -1, "aria-hidden": "true" });
    const dirInput = h("input", { type: "file", multiple: true, class: "u-sr-only", tabIndex: -1, "aria-hidden": "true" });
    dirInput.setAttribute("webkitdirectory", "");
    const pickFiles = h("button", { type: "button", class: "ui-btn ui-btn--primary ui-btn--big" }, icon("file"), h("span", { text: o.fileButton || "파일 고르기" }));
    const pickDir = h("button", { type: "button", class: "ui-btn ui-btn--big" }, icon("folder"), h("span", { text: o.folderButton || "폴더 고르기" }));
    const status = h("p", { class: "ui-drop-status", role: "status", "aria-live": "polite" });
    const titleText = o.title || "TIFF·PNG·JPG 파일이나 폴더를 끌어 놓으세요";
    const titleEl = h("p", { class: "ui-drop-title", text: titleText });
    const iconBox = h("div", { class: "ui-drop-icon", "aria-hidden": "true" }, icon("upload"));
    const el = h("div", { class: ["ui-drop", o.compact && "ui-drop--compact", o.class] },
        iconBox,
        titleEl,
        h("p", { class: "ui-drop-hint", text: o.hint || "폴더 이름이 조건 이름이 됩니다." }),
        h("div", { class: "ui-drop-actions" }, pickFiles, o.folders === false ? null : pickDir),
        status, fileInput, dirInput
    );

    function setOver(on) {
        el.classList.toggle("is-over", on);
        titleEl.textContent = on ? "여기에 놓으세요" : titleText;
    }
    let doneTimer = null;
    function setDone(on) {
        if (doneTimer) { clearTimeout(doneTimer); doneTimer = null; }
        el.classList.toggle("is-done", on);
        iconBox.replaceChildren(icon(on ? "check" : "upload"));
        if (on) doneTimer = setTimeout(() => setDone(false), 1800);
    }

    let busy = false;
    function setBusy(b, text) {
        busy = b;
        el.classList.toggle("is-busy", b);
        status.textContent = text || "";
    }

    function finish(list) {
        const files = [];
        const skipped = [];
        for (const it of list) {
            const lower = it.path.toLowerCase();
            if (accept.some((ext) => lower.endsWith(ext))) files.push(it);
            else skipped.push(it.path);
        }
        files.sort((a, b) => (a.path < b.path ? -1 : a.path > b.path ? 1 : 0));
        skipped.sort();
        const truncated = files.length > MAX_FILES;
        const out = truncated ? files.slice(0, MAX_FILES) : files;
        setBusy(false, "");
        o.onFiles({ files: out, skipped, truncated });
    }

    pickFiles.addEventListener("click", () => fileInput.click());
    pickDir.addEventListener("click", () => dirInput.click());
    fileInput.addEventListener("change", () => {
        const list = Array.from(fileInput.files || []).map((f) => ({ file: f, path: f.name }));
        fileInput.value = "";
        if (list.length) finish(list);
    });
    dirInput.addEventListener("change", () => {
        const list = Array.from(dirInput.files || []).map((f) => ({ file: f, path: cleanPath(f.webkitRelativePath || f.name) }));
        dirInput.value = "";
        if (list.length) finish(list);
    });

    let depth = 0;
    el.addEventListener("dragenter", (e) => {
        if (!hasFiles(e)) return;
        e.preventDefault();
        depth += 1;
        setOver(true);
    });
    el.addEventListener("dragover", (e) => {
        if (!hasFiles(e)) return;
        e.preventDefault();
        e.dataTransfer.dropEffect = "copy";
    });
    el.addEventListener("dragleave", () => {
        depth = Math.max(0, depth - 1);
        if (!depth) setOver(false);
    });
    el.addEventListener("drop", async (e) => {
        if (!hasFiles(e)) return;
        e.preventDefault();
        e.stopPropagation();
        depth = 0;
        setOver(false);
        if (busy) return;
        setBusy(true, "파일을 읽는 중입니다…");
        try {
            const list = await readDataTransfer(e.dataTransfer, (n) => setBusy(true, "파일 " + n + "개를 찾았습니다…"));
            if (list.length) finish(list);
            else setBusy(false, "파일을 찾지 못했습니다. [파일 고르기]로 골라 주세요.");
        } catch (err) {
            setBusy(false, "파일을 읽지 못했습니다. [파일 고르기]로 다시 골라 주세요. (원인: " + String(err && err.message ? err.message : err) + ")");
        }
    });

    return {
        el,
        /** 다 받았음을 잠깐 보인다(✓). */
        done: () => setDone(true),
        /** 파일 고르기 창을 연다(다른 단추에서 부를 때). */
        pickFiles: () => fileInput.click(),
        pickFolder: () => dirInput.click()
    };
}

function hasFiles(e) {
    const types = e.dataTransfer ? e.dataTransfer.types : null;
    if (!types) return false;
    for (let i = 0; i < types.length; i++) if (types[i] === "Files") return true;
    return false;
}

function cleanPath(p) {
    return String(p).replace(/\\/g, "/").replace(/^\/+/, "");
}

/**
 * 놓은 것(DataTransfer)에서 파일과 상대 경로를 읽는다. 폴더는 끝까지 들어간다.
 * 항목 목록은 이벤트가 끝나면 비므로, 처음에 엔트리를 모두 꺼내 둔다.
 */
export async function readDataTransfer(dt, onCount) {
    const out = [];
    const entries = [];
    const loose = [];
    const items = dt.items ? Array.from(dt.items) : [];
    for (const it of items) {
        if (it.kind !== "file") continue;
        const entry = typeof it.webkitGetAsEntry === "function" ? it.webkitGetAsEntry() : null;
        if (entry) entries.push(entry);
        else {
            const f = it.getAsFile();
            if (f) loose.push(f);
        }
    }
    if (!items.length && dt.files) for (const f of Array.from(dt.files)) loose.push(f);
    for (const f of loose) out.push({ file: f, path: f.name });
    for (const entry of entries) {
        await walk(entry, out, onCount);
        if (out.length > MAX_FILES * 2) break; // 상한을 크게 넘으면 더 읽지 않는다
    }
    return out;
}

async function walk(entry, out, onCount) {
    if (entry.isFile) {
        const file = await new Promise((res, rej) => entry.file(res, rej));
        out.push({ file, path: cleanPath(entry.fullPath || file.name) });
        if (onCount && out.length % 25 === 0) onCount(out.length);
        return;
    }
    if (!entry.isDirectory) return;
    const reader = entry.createReader();
    // readEntries는 한 번에 일부(100개 안팎)만 주므로 빈 목록이 올 때까지 부른다.
    for (;;) {
        const batch = await new Promise((res, rej) => reader.readEntries(res, rej));
        if (!batch.length) break;
        for (const child of batch) {
            await walk(child, out, onCount);
            if (out.length > MAX_FILES * 2) return;
        }
    }
}
