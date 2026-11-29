"use strict";
// Cu pad 분석 · TIFF 장비 정보 확인 화면.
//
// - API와 보고(REPORT) JSON의 모양은 src/web.rs 맨 위 주석에 있다.
// - 장비 정보 텍스트는 언제나 textContent와 DOM API로만 넣는다(innerHTML을 쓰지 않는다).
// - CSP(script-src 'self', style-src 'self') 때문에 인라인 스크립트·style 속성·eval을 쓰지 않는다.
//   위치·크기는 요소의 style 값을 스크립트로 바꾼다(CSSOM은 CSP가 막지 않는다).
// - 몇 해 전 Edge·Chrome에서도 돌도록 ES2019까지의 문법만 쓴다(?.·??·top-level await 없음).
// - 아래 PG 묶음의 순수 함수는 node로 점검할 수 있게 module.exports로도 내보낸다.

(function () {
    // ───────────────────────── 순수 함수 (DOM을 쓰지 않는다) ─────────────────────────
    const PG = {};

    /** null·undefined이면 기본값. */
    function or(v, d) {
        return v === undefined || v === null ? d : v;
    }
    PG.or = or;

    /** 객체에서 경로로 값을 꺼낸다. 중간이 없으면 undefined. */
    function get(obj, path) {
        let cur = obj;
        for (let i = 0; i < path.length; i++) {
            if (cur === undefined || cur === null) return undefined;
            cur = cur[path[i]];
        }
        return cur;
    }
    PG.get = get;

    /** 소수 끝의 0을 지운다. "52.0000" → "52", "0.50" → "0.5". 지수 표기는 가수만 다룬다. */
    function stripZeros(s) {
        const m = /^([+-]?\d*\.\d*?)0*([eE][+-]?\d+)?$/.exec(s);
        if (!m) return s;
        let mant = m[1];
        if (mant.charAt(mant.length - 1) === ".") mant = mant.slice(0, -1);
        return mant + (m[2] || "");
    }
    PG.stripZeros = stripZeros;

    /** 숫자 글자의 유효 숫자 개수. 숫자가 아니면 -1. */
    function significantDigits(s) {
        const m = /^\s*[+-]?(\d*)(?:\.(\d*))?(?:[eE][+-]?\d+)?\s*$/.exec(String(s));
        if (!m || (m[1] === "" && (m[2] === undefined || m[2] === ""))) return -1;
        let digits = (m[1] || "") + (m[2] || "");
        digits = digits.replace(/^0+/, "");
        if (m[2] === undefined || m[2] === "") digits = digits.replace(/0+$/, "");
        return digits.length;
    }
    PG.significantDigits = significantDigits;

    /**
     * 긴 숫자를 유효 6자리로 짧게 쓴다. 소수점이나 지수가 있는 숫자 하나일 때만 줄이고, 정수(개수·번호)는
     * 그대로 둔다. 줄일 것이 없으면 null.
     * 예: "0.907571211037051" → "0.907571", "1.035264e-05" → "1.03526e-05", "3.37e-09" → null.
     */
    function shortenNumber(s) {
        const text = String(s).trim();
        const m = /^([+-]?(?:\d+\.\d*|\.\d+|\d+))([eE][+-]?\d+)?$/.exec(text);
        if (!m) return null;
        const mant = m[1];
        const exp = m[2] || "";
        if (mant.indexOf(".") < 0 && exp === "") return null;
        if (significantDigits(mant) <= 6) return null;
        const n = Number(mant);
        if (!isFinite(n)) return null;
        let short = n.toPrecision(6);
        if (short.indexOf("e") >= 0 && exp !== "") return null; // 가수가 지수 표기로 바뀌면 두 지수가 겹치므로 두지 않는다
        short = stripZeros(short) + exp;
        return short.length < text.length ? short : null;
    }
    PG.shortenNumber = shortenNumber;

    /** "[구역] 키=값" 꼴을 {head: "[구역] 키=", value: "값"}으로 나눈다. "="가 없으면 null. */
    function splitCopy(line) {
        const s = String(line);
        const close = s.charAt(0) === "[" ? s.indexOf("]") : -1;
        const eq = s.indexOf("=", close < 0 ? 0 : close);
        if (eq < 0) return null;
        return { head: s.slice(0, eq + 1), value: s.slice(eq + 1) };
    }
    PG.splitCopy = splitCopy;

    /** 옮겨 적을 줄의 값이 긴 숫자면 짧게 쓴 줄을, 아니면 null. */
    function shortenCopy(line) {
        const parts = splitCopy(line);
        if (!parts) return null;
        const short = shortenNumber(parts.value);
        return short === null ? null : parts.head + short;
    }
    PG.shortenCopy = shortenCopy;

    /** 숫자를 유효 6자리 이내로 보기 좋게 쓴다. 없으면 대신 글자. */
    function fmt6(x, missing) {
        if (typeof x !== "number" || !isFinite(x)) return missing === undefined ? "없음" : missing;
        if (Number.isInteger(x) && Math.abs(x) < 1e15) return String(x);
        return stripZeros(x.toPrecision(6));
    }
    PG.fmt6 = fmt6;

    /** 각도(도)를 "52.00°"로 쓴다. */
    function fmtDeg(x) {
        if (typeof x !== "number" || !isFinite(x)) return "없음";
        return x.toFixed(2) + "°";
    }
    PG.fmtDeg = fmtDeg;

    /** 상대 오차(비율)를 백분율 글자로. */
    function fmtPercent(ratio) {
        if (typeof ratio !== "number" || !isFinite(ratio)) return "알 수 없음";
        const p = ratio * 100;
        if (p === 0) return "0%";
        if (Math.abs(p) < 0.001) return "0.001% 미만";
        return stripZeros(p.toPrecision(3)) + "%";
    }
    PG.fmtPercent = fmtPercent;

    /** 바이트 수를 읽기 좋게. */
    function fmtBytes(n) {
        if (typeof n !== "number" || !isFinite(n) || n < 0) return "크기 모름";
        if (n < 1024) return n + " B";
        if (n < 1024 * 1024) return (n / 1024).toFixed(1) + " KB";
        if (n < 1024 * 1024 * 1024) return (n / 1024 / 1024).toFixed(1) + " MB";
        return (n / 1024 / 1024 / 1024).toFixed(2) + " GB";
    }
    PG.fmtBytes = fmtBytes;

    /** 장비 정보 한 줄을 옮겨 적는 꼴 "[구역] 줄"로. 빈 줄이면 null. */
    function metaLineCopy(section, text) {
        const t = String(or(text, "")).trim();
        if (t === "") return null;
        if (t.charAt(0) === "[" || t.charAt(0) === "<") return t;
        return section ? "[" + section + "] " + t : t;
    }
    PG.metaLineCopy = metaLineCopy;

    /** 숫자 찾기 결과 하나를 옮겨 적는 꼴로. */
    function matchCopy(m) {
        const s = m.source || {};
        if (s.kind === "tag") return "[태그 " + s.tag + " " + or(s.tag_name, "") + "] " + or(m.raw_line, "");
        return metaLineCopy(s.section, m.raw_line) || String(or(m.raw_line, ""));
    }
    PG.matchCopy = matchCopy;

    /** 데이터 바 추정을 옮겨 적기 좋은 한 줄로. */
    function databarLine(db, truncated) {
        const d = db || {};
        const parts = [];
        if (typeof d.meta_height === "number") {
            parts.push(d.meta_height > 0 ? "장비 정보 " + d.meta_height + "행" : "장비 정보 0행(없음)");
        } else {
            parts.push("장비 정보 단서 없음");
        }
        if (d.pixel) parts.push("화소 추정 " + d.pixel.height + "행(" + d.pixel.top_row + "행부터)");
        else if (truncated) parts.push("화소는 파일이 잘려 확인 불가");
        else parts.push("화소로 못 찾음");
        if (d.agree === true) parts.push("일치");
        else if (d.agree === false) parts.push("불일치");
        return "데이터 바: " + parts.join(" · ");
    }
    PG.databarLine = databarLine;

    /**
     * 미리보기에 그을 데이터 바 경계. {row, height, from} 또는 null.
     * 화소 추정이 있으면 그것을, 없으면 장비 정보의 높이로 아래에서 센다.
     */
    function databarTop(report) {
        const d = get(report, ["databar"]) || {};
        if (d.pixel && typeof d.pixel.top_row === "number") {
            return { row: d.pixel.top_row, height: d.pixel.height, from: d.agree === true ? "화소 추정·장비 정보 일치" : "화소 추정" };
        }
        const total = or(get(report, ["decode", "height"]), get(report, ["tiff", "pages", or(get(report, ["tiff", "main_page"]), 0), "height"]));
        if (typeof d.meta_height === "number" && d.meta_height > 0 && typeof total === "number" && total > d.meta_height) {
            return { row: total - d.meta_height, height: d.meta_height, from: "장비 정보" };
        }
        return null;
    }
    PG.databarTop = databarTop;

    /** 데이터 바 한눈 요약. */
    function databarChip(db) {
        const d = db || {};
        if (d.pixel) return d.pixel.height + "행 (추정)";
        if (typeof d.meta_height === "number") return d.meta_height > 0 ? d.meta_height + "행 (장비 정보)" : "없음 (추정)";
        return "찾지 못함";
    }
    PG.databarChip = databarChip;

    /** CASE 코드의 짧은 이름. */
    function caseShort(code) {
        switch (code) {
            case "case1": return "CASE 1";
            case "case2": return "CASE 2";
            case "other_tilt": return "다른 기울기";
            case "not_ion_beam": return "이온빔 아님";
            default: return "판단 불가";
        }
    }
    PG.caseShort = caseShort;

    /** 사용자가 넣은 숫자를 읽는다. 쉼표 소수점("512,3")도 받는다. 0 이하·숫자 아님이면 null. */
    function parseUserNumber(s) {
        let t = String(or(s, "")).trim().replace(/\s+/g, "");
        if (t.indexOf(".") < 0 && /^\d+,\d+$/.test(t)) t = t.replace(",", ".");
        if (!/^[+]?(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?$/.test(t)) return null;
        const n = Number(t);
        return isFinite(n) && n > 0 ? n : null;
    }
    PG.parseUserNumber = parseUserNumber;

    /** 미리보기 바이트("PGPV" + 폭 + 높이 + 배율 + 회색 화소)를 읽는다. 잘못되면 한국어 Error. */
    function parsePreview(buf) {
        if (!buf || buf.byteLength < 16) throw new Error("미리보기 자료가 너무 짧습니다. 프로그램을 다시 실행해 주세요.");
        const view = new DataView(buf);
        const magic = String.fromCharCode(view.getUint8(0), view.getUint8(1), view.getUint8(2), view.getUint8(3));
        if (magic !== "PGPV") throw new Error("미리보기 자료의 형식이 맞지 않습니다. 프로그램을 다시 실행해 주세요.");
        const width = view.getUint32(4, true);
        const height = view.getUint32(8, true);
        const scale = view.getFloat32(12, true);
        if (width < 1 || height < 1 || width > 16384 || height > 16384) throw new Error("미리보기 크기(" + width + "x" + height + ")가 잘못되었습니다.");
        if (buf.byteLength < 16 + width * height) throw new Error("미리보기 화소가 모자랍니다. 프로그램을 다시 실행해 주세요.");
        return { width: width, height: height, scale: isFinite(scale) && scale >= 1 ? scale : 1, pixels: new Uint8Array(buf, 16, width * height) };
    }
    PG.parsePreview = parsePreview;

    /** 장비 정보 블록이 FEI 태그(34682, 34680)인가. */
    function isFeiBlock(b) {
        return !!b && (b.tag === 34682 || b.tag === 34680);
    }
    PG.isFeiBlock = isFeiBlock;

    /**
     * FEI 장비 정보의 상태: "ini"(INI 장비 정보 있음), "missing"(태그 없음), "empty"(태그가 비어 있음),
     * "base64"(base64 XML뿐), "other"(INI 꼴이 아님). fei_tags가 없는 옛 보고는 FEI 블록이 있으면 "ini"로 본다.
     */
    function feiStatus(report) {
        const blocks = (report && report.meta_blocks) || [];
        const tags = report && report.fei_tags;
        if (!Array.isArray(tags)) return blocks.some(isFeiBlock) ? "ini" : "missing";
        if (tags.some(function (t) { return t.state === "ini"; })) return "ini";
        if (!tags.length) return "missing";
        if (tags.some(function (t) { return t.state === "empty"; })) return "empty";
        if (tags.some(function (t) { return t.state === "base64_xml"; })) return "base64";
        return "other";
    }
    PG.feiStatus = feiStatus;

    /** 줄 목록을 글자로 거른다(대소문자 무시). */
    function filterLines(lines, query) {
        const q = String(or(query, "")).trim().toLowerCase();
        if (!q) return lines.slice();
        return lines.filter(function (l) {
            return String(or(l.text, "")).toLowerCase().indexOf(q) >= 0 || ("[" + or(l.section, "") + "]").toLowerCase().indexOf(q) >= 0;
        });
    }
    PG.filterLines = filterLines;

    /** 한 줄로 붙은 XML을 읽기 좋게 나눈다: ">" 바로 뒤에 "<"가 오면 줄을 바꾼다(CLI `render::break_xml_tags`와 같다). */
    function breakXmlTags(xml) {
        return String(or(xml, "")).replace(/></g, ">\n<");
    }
    PG.breakXmlTags = breakXmlTags;

    /** 잠정 해석의 단위 설명(CLI `render::UNIT_NOTE`와 같은 글). */
    PG.UNIT_NOTE = "각도는 라디안(공개된 실제 전자빔 TIFF로 확인, 이온빔은 잠정), 길이는 미터(공개된 실제 TIFF로 확인)로 봅니다. 원문 값을 함께 보이니 원문 그대로 적어 주세요.";

    /** CD 자리의 글: 아직 찾지 않음 / 찾지 못함. */
    const CD_PENDING_COPY = "CD: 아직 찾지 못함(CD 찾기를 하지 않음)";
    const CD_NOT_FOUND_COPY = "CD: 찾지 못함";
    PG.CD_PENDING_COPY = CD_PENDING_COPY;
    PG.CD_NOT_FOUND_COPY = CD_NOT_FOUND_COPY;

    /** 보고에서 처음 보이는 "옮겨 적을 줄" 목록을 만든다. 맨 앞은 CD 자리다. */
    function initialLines(report) {
        const cd = [];
        const rest = [];
        const tl = report.transcribe_lines || [];
        for (let i = 0; i < tl.length; i++) {
            const t = tl[i];
            const found = t.status === "found" && t.copy;
            const req = t.requirement || (t.required ? "필수" : "권장");
            if (t.kind === "cd") {
                cd.push({
                    label: t.label || "CD", req: "필수",
                    copy: found ? t.copy : CD_PENDING_COPY,
                    missing: !found, cdState: found ? "found" : "pending",
                    note: t.note || null, wanted: t.wanted,
                    source: found && t.source ? t.source.label : null,
                    kind: "cd"
                });
                continue;
            }
            rest.push({
                label: t.label,
                req: req,
                copy: found ? t.copy : t.wanted + " → " + (t.note || "없음"),
                missing: !found,
                empty: !!(found && t.empty),
                note: t.note || null,
                wanted: t.wanted,
                source: found && t.source ? t.source.label : null,
                kind: "report"
            });
        }
        // 옛 서버(CD 줄을 주지 않음)여도 CD 자리는 남긴다.
        if (!cd.length) cd.push({ label: "CD", req: "필수", copy: CD_PENDING_COPY, missing: true, cdState: "pending", note: null, wanted: "CD", source: null, kind: "cd" });
        const out = cd.slice();
        out.push({ label: "TIFF 구조", req: "필수", copy: "TIFF 구조: " + or(get(report, ["tiff", "structure_line"]), "알 수 없음"), missing: false, kind: "fixed" });
        out.push({ label: "데이터 바(추정)", req: "필수", copy: databarLine(report.databar, !!(report.decode && report.decode.truncated_rows > 0)), missing: false, kind: "fixed" });
        const dec = report.decode || {};
        if (dec.ok === false) {
            out.push({ label: "화소를 읽지 못한 까닭", req: "필수", copy: "화소 읽기 실패: " + or(dec.error, "까닭 모름"), missing: false, kind: "fixed" });
        }
        // 필수 줄을 한 묶음으로 앞에, 권장 줄을 뒤에 둔다(서버 순서는 그대로 지킨다).
        rest.filter(function (l) { return l.req === "필수"; }).forEach(function (l) { out.push(l); });
        rest.filter(function (l) { return l.req !== "필수"; }).forEach(function (l) { out.push(l); });
        for (let j = 0; j < out.length; j++) out[j].checked = true;
        return out;
    }
    PG.initialLines = initialLines;

    /**
     * CD 자리를 한 줄로 바꾼다(사용자가 CD 찾기에서 고른 줄, 또는 "찾지 못함"). 바뀐 목록을 돌려준다.
     * state는 "picked" 또는 "notfound".
     */
    function setCdSlot(lines, copy, state, source) {
        const kept = lines.filter(function (l) { return l.kind !== "cd"; });
        kept.unshift({
            label: "CD", req: "필수", copy: copy, missing: false, cdState: state, note: null,
            wanted: "CD", source: source || null, kind: "cd", checked: true
        });
        return kept;
    }
    PG.setCdSlot = setCdSlot;

    /** 사용자가 아는 CASE의 글. */
    function userCaseLabel(code) {
        switch (code) {
            case "case1": return "CASE 1(정면 90° 관찰, 스테이지 52°)";
            case "case2": return "CASE 2(52° 비스듬히 관찰, 스테이지 0°)";
            case "unknown": return "모름";
            default: return "아직 고르지 않음";
        }
    }
    PG.userCaseLabel = userCaseLabel;

    /** 사용자가 고른 CASE가 프로그램의 잠정 판정과 다른가(모름·안 고름은 다르지 않다고 본다). */
    function caseDiffers(userCase, programCode) {
        return (userCase === "case1" || userCase === "case2") && userCase !== programCode;
    }
    PG.caseDiffers = caseDiffers;

    /**
     * 복사할 글을 만든다. lines의 번호는 화면 번호(1부터) 그대로 쓴다.
     * CD 줄을 하나도 넣지 않았으면 "CD: 찾지 못함"을 따로 적는다. extra.remaining이 숫자면 끝에 남은 점검표 문항 수를 적는다.
     */
    function buildCopyText(file, lines, answers, extra) {
        const r = file.report || {};
        const a0 = answers || {};
        const out = [];
        out.push("[파일] " + or(get(r, ["file", "name"]), file.name) + (get(r, ["file", "synthetic"]) ? " (합성 예시)" : ""));
        out.push("[사용자가 아는 CASE] " + userCaseLabel(a0.userCase));
        out.push("[프로그램 잠정 판정] " + or(get(r, ["facts", "case", "label"]), "판단 불가") + " · 잠정");
        const hasCd = lines.some(function (l) { return l.kind === "cd" && l.checked; });
        if (!hasCd) out.push("[CD] " + CD_NOT_FOUND_COPY + " (복사에 넣은 CD 줄 없음)");
        for (let i = 0; i < lines.length; i++) {
            if (lines[i].checked) out.push((i + 1) + ". " + lines[i].copy);
        }
        const a = [];
        if (a0.databar) a.push("데이터 바 질문: " + a0.databar);
        if (a0.image) a.push("이미지 질문: " + a0.image);
        if (a0.imageNote) a.push("이미지가 다른 점: " + a0.imageNote);
        if (a.length) out.push("[미리보기 확인] " + a.join(" / "));
        if (extra && typeof extra.remaining === "number") out.push(remainingLine(extra.remaining));
        return out.join("\n");
    }
    PG.buildCopyText = buildCopyText;

    /** 점검표에 남은 문항 수를 적는 한 줄. */
    function remainingLine(n) {
        return n > 0 ? "[회사에서 확인해 올 것] " + n + "문항 남음" : "[회사에서 확인해 올 것] 모두 답함";
    }
    PG.remainingLine = remainingLine;

    /**
     * 점검표에서 아직 답하지 않은 문항 수(8문항). c는 {exe, browser, case1, case2, preview, cdHeight, cdPad, tilt1, tilt2}.
     * case1·case2·preview는 참·거짓, 나머지는 답한 글(빈 글이면 답 없음).
     */
    function countRemaining(c) {
        const s = function (v) { return String(or(v, "")).trim() !== ""; };
        let n = 0;
        if (!s(c.exe)) n++;
        if (!s(c.browser)) n++;
        if (!c.case1) n++;
        if (!c.case2) n++;
        if (!c.preview) n++;
        if (!s(c.cdHeight)) n++;
        if (!s(c.cdPad)) n++;
        if (!s(c.tilt1) || !s(c.tilt2)) n++;
        return n;
    }
    PG.countRemaining = countRemaining;

    /** 이미 연 파일을 다시 불러왔을 때의 상태 줄. {text, error}. */
    function preloadStatus(total, failed) {
        let text = "이미 연 파일 " + total + "개를 다시 불러왔습니다.";
        if (failed > 0) text += " 이 가운데 " + failed + "개는 읽지 못했습니다 — 아래 카드에서 까닭을 확인하세요.";
        return { text: text, error: failed > 0 };
    }
    PG.preloadStatus = preloadStatus;

    /** 끌어 놓은 항목이 폴더로 보이는가(크기 0, 형식 없음, 이름에 확장자 없음). */
    function looksLikeFolder(file) {
        if (!file) return false;
        const name = String(or(file.name, ""));
        return file.size === 0 && !file.type && name.indexOf(".") < 0;
    }
    PG.looksLikeFolder = looksLikeFolder;

    /** 답을 잠시 남겨 둘 열쇠(파일 이름 + 크기). */
    function sessionKey(name, size) {
        return "pg-answers:" + String(or(name, "")) + ":" + String(or(size, ""));
    }
    PG.sessionKey = sessionKey;

    if (typeof module !== "undefined" && module.exports) module.exports = PG;
    if (typeof document === "undefined") return;

    // ───────────────────────── 화면 ─────────────────────────
    const MAX_UPLOAD = 1024 * 1024 * 1024;
    const PREVIEW_MAX = 1600;
    const HIRES_MAX = 4096;
    const DISCONNECTED = "프로그램과 연결이 끊겼습니다. exe가 켜져 있는지 확인하고, 꺼졌다면 다시 실행해 새로 열린 화면을 써 주세요.";
    const FILE_UNREADABLE = "이 파일을 브라우저가 읽지 못했습니다(다른 프로그램이 열고 있거나, 옮겨졌거나, 폴더일 수 있습니다). 파일을 바탕 화면에 복사한 뒤 다시 열어 주세요.";
    const FOLDER_REFUSED = "폴더는 열 수 없습니다. 폴더 안의 TIFF 파일을 골라 주세요.";
    const PREVIEW_LIMIT = 8;
    const PREVIEW_LIMIT_NOTE = "미리보기는 최근 " + PREVIEW_LIMIT + "개까지만 됩니다. 장비 정보와 옮겨 적을 줄은 모두 남습니다.";
    const DROPPED_NOTE = "메모리에서 내린 파일입니다. 미리보기를 다시 보려면 같은 파일을 다시 여세요.";

    // 시작 중 오류가 나면 시작 안내 문단에 적는다(화면이 말없이 멈추지 않게).
    let booted = false;
    window.addEventListener("error", function (e) {
        if (booted) return;
        const note = document.getElementById("boot-note");
        if (!note) return;
        note.hidden = false;
        note.appendChild(document.createTextNode(" 시작 중 오류: " + String(e && e.message ? e.message : "알 수 없음")));
    });

    const tokenMeta = document.querySelector('meta[name="session-token"]');
    const token = tokenMeta ? tokenMeta.content : "";
    const versionMeta = document.querySelector('meta[name="app-version"]');

    const $ = function (sel) { return document.querySelector(sel); };
    const ui = {
        files: $("#files"), choose: $("#choose"), drop: $("#drop"), status: $("#status"),
        progressWrap: $("#progress-wrap"), progress: $("#progress"),
        nav: $("#file-nav"), list: $("#file-list"), count: $("#file-count"), cards: $("#cards"),
        close: $("#close"), closed: $("#closed"), version: $("#version"),
        sample1: $("#sample1"), sample2: $("#sample2")
    };

    const state = { files: [], selected: null, nextKey: 1, queue: Promise.resolve(), busy: 0 };

    // ── DOM 도우미 ──
    function h(tag, props, kids) {
        const e = document.createElement(tag);
        if (props) {
            const keys = Object.keys(props);
            for (let i = 0; i < keys.length; i++) {
                const k = keys[i];
                const v = props[k];
                if (v === undefined || v === null || v === false) continue;
                if (k === "class") e.className = v;
                else if (k === "text") e.textContent = String(v);
                else if (k.slice(0, 2) === "on" && typeof v === "function") e.addEventListener(k.slice(2), v);
                else if (["type", "value", "checked", "disabled", "hidden", "id", "name", "title", "placeholder", "htmlFor", "tabIndex", "open", "autocomplete"].indexOf(k) >= 0) e[k] = v;
                else e.setAttribute(k, v === true ? "" : String(v));
            }
        }
        add(e, kids);
        return e;
    }
    function add(parent, kids) {
        if (kids === undefined || kids === null) return parent;
        if (!Array.isArray(kids)) kids = [kids];
        for (let i = 0; i < kids.length; i++) {
            const k = kids[i];
            if (k === undefined || k === null || k === false) continue;
            parent.appendChild(typeof k === "string" || typeof k === "number" ? document.createTextNode(String(k)) : k);
        }
        return parent;
    }
    function clear(e) {
        while (e.firstChild) e.removeChild(e.firstChild);
        return e;
    }
    function chip(text, cls) {
        return h("span", { class: "chip" + (cls ? " " + cls : ""), text: text });
    }
    function btn(text, onclick, cls, extra) {
        const p = Object.assign({ type: "button", class: "btn" + (cls ? " " + cls : ""), text: text, onclick: onclick }, extra || {});
        return h("button", p);
    }

    // ── 상태 줄 ──
    let statusTimer = null;
    function setStatus(text, isError) {
        ui.status.textContent = text || "";
        ui.status.classList.toggle("is-error", !!isError);
    }
    function startWork(text) {
        state.busy++;
        ui.progressWrap.hidden = false;
        ui.progress.removeAttribute("value"); // 값이 없으면 "진행 중" 막대로 보인다
        const t0 = Date.now();
        setStatus(text);
        if (statusTimer) clearInterval(statusTimer);
        statusTimer = setInterval(function () {
            const s = Math.floor((Date.now() - t0) / 1000);
            if (s >= 2) setStatus(text + " (" + s + "초 지남. 큰 파일은 시간이 걸립니다.)");
        }, 1000);
    }
    function endWork() {
        state.busy = Math.max(0, state.busy - 1);
        if (statusTimer) { clearInterval(statusTimer); statusTimer = null; }
        if (state.busy === 0) ui.progressWrap.hidden = true;
    }

    // ── API ──
    async function api(path, options) {
        const opts = Object.assign({}, options || {});
        opts.headers = Object.assign({ "X-Session-Token": token }, opts.headers || {});
        let res;
        try {
            res = await fetch(path, opts);
        } catch (e) {
            // 서버가 꺼졌을 때와 브라우저가 올릴 파일을 읽지 못했을 때 모두 여기로 온다. 부르는 쪽이 가린다.
            const err = new Error(DISCONNECTED);
            err.network = true;
            throw err;
        }
        if (!res.ok) {
            let message = null;
            try { message = (await res.json()).error; } catch (e) { message = null; }
            const err = new Error(message || ("요청이 실패했습니다(HTTP " + res.status + "). 프로그램을 다시 실행해 주세요."));
            err.status = res.status;
            throw err;
        }
        return res;
    }

    /** 서버가 살아 있는지 짧게 묻는다. */
    async function serverAlive() {
        try {
            await apiJson("/api/files");
            return true;
        } catch (e) {
            return !e.network;
        }
    }
    async function apiJson(path, options) {
        const res = await api(path, options);
        try {
            return await res.json();
        } catch (e) {
            throw new Error("프로그램의 답을 읽지 못했습니다. 프로그램을 다시 실행해 주세요.");
        }
    }

    // ── 파일 목록 ──
    function newFile(id, name, report, error) {
        const f = {
            key: state.nextKey++, id: id, name: name, report: report || null, error: error || null,
            lines: report ? PG.initialLines(report) : [], short: false, recOpen: false,
            answers: { databar: "", image: "", imageNote: "", userCase: "" },
            previewDropped: false,
            preview: null, el: null, parts: {}
        };
        state.files.push(f);
        return f;
    }

    // ── 답 잠시 남기기(같은 탭을 새로 고칠 때만. sessionStorage는 탭을 닫으면 사라진다) ──
    function storageGet(key) {
        try { return window.sessionStorage.getItem(key); } catch (e) { return null; }
    }
    function storageSet(key, value) {
        try { window.sessionStorage.setItem(key, value); } catch (e) { /* 저장할 수 없으면 그냥 둔다 */ }
    }
    function fileKey(f) {
        return PG.sessionKey(fileLabel(f), get(f.report, ["file", "size"]));
    }
    function persist(f) {
        if (!f || !f.report) return;
        const added = f.lines.filter(function (l) { return l.kind === "added"; }).map(function (l) { return { copy: l.copy, label: l.label }; });
        const cd = f.lines.filter(function (l) { return l.kind === "cd" && (l.cdState === "picked" || l.cdState === "notfound"); })[0];
        storageSet(fileKey(f), JSON.stringify({
            answers: f.answers, added: added,
            cd: cd ? { copy: cd.copy, state: cd.cdState, source: cd.source } : null
        }));
    }
    function restore(f) {
        const raw = storageGet(fileKey(f));
        if (!raw) return false;
        let saved = null;
        try { saved = JSON.parse(raw); } catch (e) { return false; }
        if (!saved || typeof saved !== "object") return false;
        const a = saved.answers || {};
        ["databar", "image", "imageNote", "userCase"].forEach(function (k) { if (typeof a[k] === "string") f.answers[k] = a[k]; });
        if (saved.cd && typeof saved.cd.copy === "string") f.lines = PG.setCdSlot(f.lines, saved.cd.copy, saved.cd.state === "notfound" ? "notfound" : "picked", saved.cd.source);
        (Array.isArray(saved.added) ? saved.added : []).forEach(function (l) {
            if (l && typeof l.copy === "string") f.lines.push({ label: String(or(l.label, "직접 추가한 줄")), req: "추가", copy: l.copy, missing: false, kind: "added", checked: true });
        });
        return true;
    }
    /** 답이 하나라도 있는가(떠나기 확인용). */
    function hasAnswers() {
        const any = state.files.some(function (f) {
            const a = f.answers || {};
            return a.databar || a.image || a.imageNote || a.userCase
                || f.lines.some(function (l) { return l.kind === "added" || l.cdState === "picked" || l.cdState === "notfound"; });
        });
        return any || checklistAnswered() > 0;
    }

    function fileLabel(f) {
        return f.report ? or(get(f.report, ["file", "name"]), f.name) : f.name;
    }

    function renderNav() {
        clear(ui.list);
        ui.nav.hidden = state.files.length === 0;
        ui.count.textContent = state.files.length ? "(" + state.files.length + "개)" : "";
        state.files.forEach(function (f, i) {
            const meta = h("span", { class: "file-tab-meta" });
            if (f.report) {
                add(meta, chip(PG.caseShort(get(f.report, ["facts", "case", "code"])) + " · 잠정", "chip-prov"));
                if (get(f.report, ["file", "synthetic"])) add(meta, chip("합성 예시", "chip-syn"));
                if (get(f.report, ["decode", "ok"]) === false) add(meta, chip("화소 못 읽음", "chip-err"));
                if (f.previewDropped && !(f.preview && f.preview.data)) add(meta, chip("미리보기 내림", "chip-dropped"));
            } else {
                add(meta, chip("읽지 못함", "chip-err"));
            }
            const b = h("button", {
                type: "button", class: "file-tab", "aria-controls": "card-" + f.key,
                "aria-current": f === state.selected ? "true" : "false",
                onclick: function () { select(f, true); }
            }, [h("span", { class: "file-tab-name", text: (i + 1) + ". " + fileLabel(f) }), meta]);
            add(ui.list, h("li", null, b));
        });
    }

    function select(f, focusCard) {
        state.selected = f;
        state.files.forEach(function (g) {
            if (g.el) g.el.classList.toggle("is-hidden", g !== f);
        });
        renderNav();
        if (f && f.report) {
            ensurePreview(f);
            if (f.preview && f.preview.data) applyZoom(f);
        }
        if (f && f.el && focusCard) {
            const title = f.el.querySelector(".card-title");
            if (title) { title.focus(); }
            f.el.scrollIntoView({ block: "start" });
        }
    }

    /** 파일 카드를 더한다. opts.restore면 이 탭에 남겨 둔 답을 다시 채운다. opts.dropped면 미리보기용 원본이 서버에 없다. */
    function addFileEntry(id, name, report, error, opts) {
        const o = opts || {};
        const f = newFile(id, name, report, error);
        if (report && o.restore) restore(f);
        if (report && o.dropped) f.previewDropped = true;
        f.el = report ? renderCard(f) : renderErrorCard(f);
        ui.cards.appendChild(f.el);
        if (report && o.dropped) showPreviewGone(f);
        updateChecklist();
        return f;
    }

    // ── 오류 카드 ──
    function renderErrorCard(f) {
        return h("article", { class: "card card-error", id: "card-" + f.key, "aria-labelledby": "title-" + f.key }, [
            h("div", { class: "card-head" }, [
                h("h2", { class: "card-title", id: "title-" + f.key, tabIndex: -1 }, [f.name, chip("읽지 못함", "chip-err")])
            ]),
            h("div", { class: "notice notice-err", role: "alert" }, [
                h("h3", { text: "이 파일을 읽지 못했습니다." }),
                h("span", { class: "quote", text: f.error }),
                h("p", { text: "이 문장도 옮겨 적어 주세요." }),
                h("p", { text: "장비에서 저장한 TIFF 파일(.tif, .tiff)인지 확인하고 [TIFF 열기]로 다시 열어 주세요." })
            ])
        ]);
    }

    // ── 파일 카드 ──
    function renderCard(f) {
        const card = h("article", { class: "card", id: "card-" + f.key, "aria-labelledby": "title-" + f.key });
        f.parts.msg = h("p", { class: "visually-hidden", "aria-live": "polite" });
        add(card, [renderHead(f), f.parts.msg]);
        add(card, renderTranscribe(f));
        add(card, renderPreviewBlock(f));
        add(card, renderCdBlock(f));
        add(card, renderFacts(f));
        add(card, renderDetails(f));
        return card;
    }

    function say(f, text) {
        if (f.parts.msg) f.parts.msg.textContent = text;
    }

    function renderHead(f) {
        const r = f.report;
        const facts = r.facts || {};
        const cs = facts.case || {};
        const tilt = cs.stage_tilt;
        const px = facts.pixel || {};
        const synthetic = !!get(r, ["file", "synthetic"]);

        const title = h("h2", { class: "card-title", id: "title-" + f.key, tabIndex: -1 }, [fileLabel(f)]);
        if (synthetic) add(title, chip("합성 예시", "chip-syn"));

        let tiltText = "없음";
        if (tilt && typeof tilt.degrees === "number") {
            tiltText = PG.fmtDeg(tilt.degrees) + (tilt.unit === "radians" ? " (라디안으로 읽음)" : tilt.unit === "degrees" ? " (도로 읽음)" : "");
        } else if (tilt) {
            tiltText = "단위 모름 (원문 " + PG.fmt6(tilt.raw) + ")";
        }
        let pxText = "없음";
        if (typeof px.width_nm === "number") {
            pxText = typeof px.height_nm === "number" && px.height_nm !== px.width_nm
                ? "가로 " + PG.fmt6(px.width_nm) + " · 세로 " + PG.fmt6(px.height_nm) + " nm/px"
                : PG.fmt6(px.width_nm) + " nm/px";
        }
        function item(k, v, cls) {
            return h("li", { class: cls || null }, [h("span", { class: "k", text: k }), h("span", { class: "v", text: v })]);
        }
        const summary = h("ul", { class: "summary", "aria-label": "한눈 요약" }, [
            item("빔", or(get(facts, ["beam", "label"]), "알 수 없음")),
            item("스테이지 기울기", tiltText),
            h("li", { class: "case-li" }, [h("span", { class: "k", text: "판정" }), h("span", { class: "v", text: or(cs.label, "판단 불가") }), " ", chip("잠정", "chip-prov")]),
            item("픽셀 크기", pxText),
            item("데이터 바", PG.databarChip(r.databar))
        ]);
        const reasons = cs.reasons || [];
        const reason = h("p", { class: "reason" }, [h("strong", { text: "판정 근거(잠정): " }), reasons.length ? reasons[reasons.length - 1] : "근거가 없습니다."]);

        const head = h("div", { class: "card-head" }, [title, summary, reason, renderUserCase(f)]);
        if (synthetic) {
            add(head, h("div", { class: "notice notice-syn" }, [
                h("h3", { text: "합성 예시입니다 (실제 장비 파일이 아님)" }),
                h("p", { text: "화면 쓰는 법을 익히는 용도입니다. 이 값은 옮겨 적지 마세요. 실제 TIFF는 [TIFF 열기]로 엽니다." })
            ]));
        }
        const feiState = PG.feiStatus(r);
        if (feiState === "empty") {
            add(head, h("div", { class: "notice notice-err", role: "note" }, [
                h("h3", { text: "이 TIFF의 FEI 장비 정보 태그는 있지만 비어 있습니다." }),
                h("ol", null, [
                    h("li", { text: "Auto Slice&View 슬라이스 영상처럼 장비 정보 없이 저장된 파일에서 흔합니다. 이 파일만으로는 빔·기울기·픽셀 크기를 알 수 없습니다." }),
                    h("li", { text: "같은 세션에서 찍은 다른 영상(예: 정렬 영상)을 열어 그 값을 쓰거나, 장비 화면의 HFW와 해상도로 nm/px를 직접 넣어야 합니다." }),
                    h("li", { text: "\"옮겨 적을 줄\"은 '없음'까지 그대로 적고, 이 파일이 슬라이스 영상인지도 적어 주세요." })
                ])
            ]));
        } else if (feiState === "base64") {
            add(head, h("div", { class: "notice notice-err", role: "note" }, [
                h("h3", { text: "이 TIFF의 장비 정보는 base64로 인코딩한 XML(태그 34680)뿐입니다." }),
                h("ol", null, [
                    h("li", { text: "INI 장비 정보(태그 34682)가 없어 값을 자동으로 읽지 못했습니다." }),
                    h("li", { text: "아래 \"장비 정보 전체 텍스트\"를 열면 풀어 쓴 XML이 보입니다. 거기서 기울기(Tilt)·픽셀 크기(PixelWidth) 줄을 찾아 그대로 적어 주세요." })
                ])
            ]));
        } else if (feiState === "other") {
            add(head, h("div", { class: "notice notice-err", role: "note" }, [
                h("h3", { text: "FEI 장비 정보 태그가 있지만 [구역]과 키=값 꼴이 아니어서 값을 읽지 못했습니다." }),
                h("p", { text: "아래 \"장비 정보 전체 텍스트\"의 원문 첫 몇 줄을 그대로 적어 주세요." })
            ]));
        } else if (feiState === "missing") {
            add(head, h("div", { class: "notice notice-err", role: "note" }, [
                h("h3", { text: "이 TIFF에는 FEI 장비 정보(태그 34682·34680)가 없습니다." }),
                h("ol", null, [
                    h("li", { text: "다른 프로그램으로 열었다가 다시 저장하면 장비 정보가 사라집니다. 장비에서 처음 저장한 원본 TIFF를 찾아 다시 열어 주세요." }),
                    h("li", { text: "원본이 없으면 아래 \"옮겨 적을 줄\"을 '없음'까지 그대로 적고, 장비 화면에서 본 스테이지 기울기·HFW(가로 시야)·해상도를 따로 적어 주세요." }),
                    h("li", { text: "이 파일을 어디에서 받았는지(장비 PC, 공유 폴더, 메일 등)도 적어 주세요." })
                ])
            ]));
        }
        const warnings = (r.warnings || []).filter(function (w) { return !(synthetic && /합성 예시/.test(w)); });
        if (warnings.length) {
            const ul = h("ul");
            warnings.forEach(function (w) { add(ul, h("li", { text: w })); });
            add(head, h("div", { class: "notice", role: "note" }, [h("h3", { text: "주의: 확인할 점 " + warnings.length + "개" }), ul]));
        }
        return head;
    }

    /** 사용자가 아는 CASE 묻기. 프로그램 추정과 다르면 알린다. */
    function renderUserCase(f) {
        const code = get(f.report, ["facts", "case", "code"]);
        const fs = h("fieldset", { class: "question case-q" }, [h("legend", { text: "이 이미지는 어떻게 찍은 것입니까? (아는 대로 고르세요)" })]);
        const box = h("div", { class: "choices" });
        const diff = h("p", { class: "notice case-diff", role: "note", hidden: true, text: "프로그램 추정과 다릅니다 — 그대로 적어 주세요. 이 차이가 중요한 정보입니다." });
        function refresh() {
            diff.hidden = !PG.caseDiffers(f.answers.userCase, code);
        }
        [["case1", "CASE 1(정면 90° 관찰, 스테이지 52°)"], ["case2", "CASE 2(52° 비스듬히 관찰, 스테이지 0°)"], ["unknown", "모름"]].forEach(function (o) {
            const input = h("input", {
                type: "radio", name: "uc-" + f.key, value: o[0], checked: f.answers.userCase === o[0],
                onchange: function () {
                    if (!input.checked) return;
                    f.answers.userCase = o[0];
                    refresh();
                    persist(f);
                    updateChecklist();
                }
            });
            add(box, h("label", null, [input, " " + o[1]]));
        });
        add(fs, [box, h("p", { class: "hint", text: "프로그램의 판정은 잠정입니다. 찍을 때의 조건을 알면 그것을 고르세요. 답은 복사 글과 점검표에 들어갑니다." }), diff]);
        refresh();
        return fs;
    }

    // ── 옮겨 적을 줄 ──
    function renderTranscribe(f) {
        const sec = h("section", { class: "block transcribe", "aria-labelledby": "tl-title-" + f.key });
        const shortBtn = btn("긴 숫자 짧게 보기(유효 6자리)", function () {
            f.short = !f.short;
            shortBtn.setAttribute("aria-pressed", f.short ? "true" : "false");
            renderLines(f);
        }, "", { "aria-pressed": "false" });
        const copyBtn = btn("선택한 줄 복사", function () { copyLines(f); }, "btn-primary");
        const allBtn = btn("모두 넣기", function () { f.lines.forEach(function (l) { l.checked = true; }); renderLines(f); }, "btn-small");
        const reqBtn = btn("필수만 넣기", function () { f.lines.forEach(function (l) { l.checked = l.req === "필수"; }); renderLines(f); }, "btn-small");
        f.parts.counts = h("span", { class: "hint" });
        f.parts.tl = h("div", { class: "tl-groups" });
        f.parts.copyFallback = h("div", { class: "copy-fallback", hidden: true });
        add(sec, [
            h("h3", { class: "block-title", id: "tl-title-" + f.key, text: "옮겨 적을 줄" }),
            h("p", { class: "section-lead lead-strong", text: "필수 줄은 꼭 적습니다. 권장 줄은 시간이 되면 적습니다. 숫자는 자릿수를 줄이지 말고 그대로 적어 주세요." }),
            h("p", { class: "section-lead", text: "번호와 함께 한 줄씩 그대로 적어 주세요. 대·소문자, 점, 지수 표기(예: 3.37e-09)까지 그대로 적습니다. '없음'인 줄도 없다고 적습니다. 체크를 끄면 복사에서 빠집니다." }),
            h("p", { class: "section-lead", text: "'(빈 값)'인 줄은 줄은 있고 값이 비어 있다는 뜻입니다('없음'과 다릅니다). 빈 값이라고 적어 주세요. [Stage] StageT와 빔 구역([IBeam] 등)의 StageTa는 둘 다 적습니다. 데이터 바가 있으면 거기 찍힌 tilt 글자(예: tilt 52 °)도 함께 적어 주세요." }),
            h("div", { class: "actions no-print" }, [shortBtn, copyBtn, allBtn, reqBtn, f.parts.counts]),
            f.parts.copyFallback,
            f.parts.tl
        ]);
        renderLines(f);
        return sec;
    }

    /** CD 찾기 칸으로 가서 값 칸에 초점을 둔다. */
    function goToCdSearch(f) {
        const input = document.getElementById("cd-v-" + f.key);
        if (!input) return;
        input.scrollIntoView({ block: "center" });
        input.focus();
    }

    /** CD 자리를 바꾸고 다시 그린다. */
    function setCd(f, copy, cdState, source) {
        f.lines = PG.setCdSlot(f.lines, copy, cdState, source);
        renderLines(f);
        markAdded(f);
        persist(f);
        flash(f.lines[0].el);
    }

    function lineItem(f, l, i) {
        const no = i + 1;
        const short = f.short && !l.missing ? PG.shortenCopy(l.copy) : null;
        const cdPending = l.kind === "cd" && l.cdState === "pending";
        const copyEl = h("div", { class: "tl-copy" });
        if (cdPending) {
            add(copyEl, ["CD → ", h("span", { class: "missing-word", text: "아직 찾지 못함" })]);
        } else if (l.missing) {
            add(copyEl, [l.wanted || l.copy.replace(/ → .*$/, ""), " → ", h("span", { class: "missing-word", text: l.note || "없음" })]);
        } else {
            add(copyEl, short || l.copy);
        }
        const meta = h("div", { class: "tl-meta" }, [
            chip(l.req, l.req === "필수" ? "chip-req" : l.req === "권장" ? "chip-rec" : "chip-add"),
            h("span", { text: l.label })
        ]);
        if (cdPending) add(meta, chip("CD 찾기에서 값을 넣어 찾고, 못 찾으면 '찾지 못함'이라고 적기", "chip-missing"));
        else if (l.missing && l.note) add(meta, chip("빔 구역에 없음 · 아래 '빔 구역 밖' 줄도 적기", "chip-missing"));
        else if (l.missing) add(meta, chip("TIFF에 없음 · '없음'이라고 적기", "chip-missing"));
        else if (l.empty) add(meta, chip("빈 값 · 줄은 있고 값이 비었음 · '빈 값'이라고 적기", "chip-missing"));
        if (l.kind === "cd" && l.note && !cdPending) add(meta, chip(l.note, "chip-prov"));
        if (l.cdState === "picked") add(meta, chip("CD 찾기에서 고른 줄", "chip-add"));
        if (l.source) add(meta, h("span", { text: "· " + l.source }));
        const body = h("div", { class: "tl-body" }, [copyEl]);
        if (short) add(body, h("div", { class: "tl-raw", text: "원문: " + l.copy }));
        add(body, meta);
        const cb = h("input", {
            type: "checkbox", checked: !!l.checked, "aria-label": no + "번 줄을 복사에 넣기", name: "tl-" + f.key + "-" + no,
            onchange: function () { l.checked = cb.checked; li.classList.toggle("is-off", !l.checked); updateCounts(f); }
        });
        const side = h("div", { class: "tl-side" });
        if (l.kind === "cd" && l.cdState !== "picked") {
            add(side, btn("CD 찾기로 가기", function () { goToCdSearch(f); }, "btn-small"));
        }
        if (l.kind === "cd" && l.cdState !== "notfound") {
            add(side, btn("찾지 못함으로 적기", function () {
                setCd(f, PG.CD_NOT_FOUND_COPY, "notfound", null);
                say(f, "CD 줄을 '찾지 못함'으로 적었습니다.");
            }, "btn-small"));
        }
        if (l.kind === "added") {
            add(side, btn("빼기", function () {
                const idx = f.lines.indexOf(l);
                if (idx >= 0) f.lines.splice(idx, 1);
                renderLines(f);
                say(f, no + "번 줄을 뺐습니다.");
                markAdded(f);
                persist(f);
            }, "btn-small", { "aria-label": no + "번 줄 빼기" }));
        }
        const li = h("li", { class: "tl" + (l.checked ? "" : " is-off") + (l.missing ? " tl-missing" : "") + (l.kind === "cd" ? " tl-cd" : "") + (cdPending ? " tl-cd-pending" : "") }, [
            h("span", { class: "tl-no", text: no + "." }),
            h("span", { class: "tl-check" }, cb),
            body, side
        ]);
        l.el = li;
        return li;
    }

    function renderLines(f) {
        const host = clear(f.parts.tl);
        let nReq = 0, nRec = 0, nAdd = 0, nOn = 0;
        const req = h("ol", { class: "tl-list", "aria-label": "필수 줄" });
        const rec = h("ol", { class: "tl-list", "aria-label": "권장 줄" });
        const added = h("ol", { class: "tl-list", "aria-label": "직접 추가한 줄" });
        f.lines.forEach(function (l, i) {
            if (l.req === "필수") nReq++; else if (l.req === "권장") nRec++; else nAdd++;
            if (l.checked) nOn++;
            add(l.req === "필수" ? req : l.req === "권장" ? rec : added, lineItem(f, l, i));
        });
        add(host, [h("h4", { class: "tl-group", text: "필수 " + nReq + "줄 (꼭 적기)" }), req]);
        if (nRec) {
            const d = h("details", { class: "tl-rec", open: f.recOpen }, [
                h("summary", { text: "권장 " + nRec + "줄 펼치기 (시간이 되면 적기 · 복사에는 들어갑니다)" }),
                rec
            ]);
            d.addEventListener("toggle", function () { f.recOpen = d.open; });
            add(host, d);
        }
        if (nAdd) add(host, [h("h4", { class: "tl-group", text: "직접 추가한 줄 " + nAdd + "줄" }), added]);
        f.counts = { req: nReq, rec: nRec, add: nAdd, on: nOn };
        updateCounts(f);
    }

    function updateCounts(f) {
        const on = f.lines.filter(function (l) { return l.checked; }).length;
        const c = f.counts || {};
        f.parts.counts.textContent = "필수 " + (c.req || 0) + "줄 · 권장 " + (c.rec || 0) + "줄 · 추가 " + (c.add || 0) + "줄 · 복사에 넣은 줄 " + on + "줄";
    }

    /** 옮겨 적을 줄에 한 줄을 더한다. 이미 있으면 그 줄을 알려 준다. isCd면 CD 자리(맨 앞)를 그 줄로 바꾼다. */
    function addLine(f, copy, label, isCd) {
        if (!copy) return;
        if (isCd) {
            const cur = f.lines.filter(function (l) { return l.kind === "cd"; });
            if (cur.length === 1 && cur[0].copy === copy) {
                cur[0].checked = true;
                renderLines(f);
                flash(cur[0].el);
                const same = "이미 1번 CD 줄에 있습니다.";
                say(f, same);
                return same;
            }
            setCd(f, copy, "picked", label);
            const msg = "CD 자리(1번 줄)를 고른 줄로 바꿨습니다.";
            say(f, msg);
            return msg;
        }
        for (let i = 0; i < f.lines.length; i++) {
            if (f.lines[i].copy === copy) {
                f.lines[i].checked = true;
                renderLines(f);
                const msg = "이미 " + (i + 1) + "번 줄에 있습니다.";
                say(f, msg);
                flash(f.lines[i].el);
                return msg;
            }
        }
        f.lines.push({ label: label || "직접 추가한 줄", req: "추가", copy: copy, missing: false, kind: "added", checked: true });
        renderLines(f);
        markAdded(f);
        persist(f);
        const msg = f.lines.length + "번 줄로 \"옮겨 적을 줄\"에 추가했습니다.";
        say(f, msg);
        flash(f.lines[f.lines.length - 1].el);
        return msg;
    }

    function flash(el) {
        if (!el) return;
        el.classList.add("flash");
        setTimeout(function () { el.classList.remove("flash"); }, 1200);
    }

    /** 추가된 줄을 장비 정보 전체 텍스트·찾기 결과에 표시한다. */
    function markAdded(f) {
        const set = {};
        f.lines.forEach(function (l) { set[l.copy] = true; });
        const nodes = f.el ? f.el.querySelectorAll("[data-copy]") : [];
        for (let i = 0; i < nodes.length; i++) {
            nodes[i].classList.toggle("is-added", !!set[nodes[i].getAttribute("data-copy")]);
        }
    }

    // ── 복사 ──
    async function copyText(text, fallbackHost) {
        let ok = false;
        try {
            if (navigator.clipboard && window.isSecureContext) {
                await navigator.clipboard.writeText(text);
                ok = true;
            }
        } catch (e) { ok = false; }
        if (!ok) {
            const ta = h("textarea", { class: "visually-hidden", readonly: "" });
            ta.value = text;
            document.body.appendChild(ta);
            ta.select();
            try { ok = document.execCommand("copy"); } catch (e) { ok = false; }
            document.body.removeChild(ta);
        }
        clear(fallbackHost);
        if (ok) {
            fallbackHost.hidden = true;
            return true;
        }
        const area = h("textarea", { readonly: "", "aria-label": "복사할 글" });
        area.value = text;
        add(fallbackHost, [h("p", { text: "클립보드를 쓸 수 없습니다. 아래 글을 Ctrl+A로 모두 선택한 뒤 Ctrl+C로 복사해 주세요." }), area]);
        fallbackHost.hidden = false;
        area.focus();
        area.select();
        return false;
    }

    async function copyLines(f) {
        const n = f.lines.filter(function (l) { return l.checked; }).length;
        if (!n) { say(f, "복사할 줄이 없습니다. 체크 상자를 켜 주세요."); setStatus("복사할 줄이 없습니다. 줄 앞의 체크 상자를 켜 주세요.", true); return; }
        const text = PG.buildCopyText(f, f.lines, f.answers, { remaining: remainingCount() });
        const ok = await copyText(text, f.parts.copyFallback);
        setStatus(ok ? n + "줄을 복사했습니다. 메모장 등에 붙여 넣으세요." : "클립보드를 쓸 수 없어 복사할 글을 상자에 띄웠습니다.", !ok);
    }

    // ── 미리보기 ──
    function renderPreviewBlock(f) {
        const sec = h("section", { class: "block block-preview", "aria-labelledby": "pv-title-" + f.key });
        const p = f.preview = { state: "idle", data: null, mode: "fit", scale: 1, hires: false, showLine: true };
        p.canvas = h("canvas", { "aria-label": "미리보기 이미지" });
        p.line = h("div", { class: "db-line", "aria-hidden": "true", hidden: true });
        p.tag = h("span", { class: "db-tag" });
        p.line.appendChild(p.tag);
        p.stage = h("div", { class: "preview-stage" }, [p.canvas, p.line]);
        p.msg = h("div", { class: "preview-msg", text: "미리보기를 준비합니다." });
        p.scroll = h("div", { class: "preview-scroll" }, [p.msg, p.stage]);
        p.stage.hidden = true;
        p.zoomLabel = h("span", { class: "zoom-label", "aria-live": "polite" });
        p.error = h("div", { class: "notice notice-err", role: "alert", hidden: true });
        const lineToggle = h("input", { type: "checkbox", checked: true, name: "pv-line-" + f.key, onchange: function () { p.showLine = lineToggle.checked; placeLine(f); } });
        p.buttons = [
            btn("화면에 맞춤", function () { p.mode = "fit"; applyZoom(f); }, "btn-small"),
            btn("축소 −", function () { zoomBy(f, 1 / 1.5); }, "btn-small", { "aria-label": "축소" }),
            btn("확대 +", function () { zoomBy(f, 1.5); }, "btn-small", { "aria-label": "확대" }),
            btn("원래 크기(1:1)", function () { zoomOne(f); }, "btn-small")
        ];
        const db = PG.databarTop(f.report);
        p.db = db;
        const legend = db
            ? "노란 점선은 데이터 바 추정 경계입니다(" + db.from + "). 선 아래 " + db.height + "행(" + db.row + "행부터, 0부터 셈)을 데이터 바로 봅니다."
            : "데이터 바 추정이 없어 선을 긋지 않았습니다. 이미지 아래쪽에 글자·눈금 띠가 있는지 눈으로 확인해 주세요.";
        add(sec, [
            h("h3", { class: "block-title", id: "pv-title-" + f.key, text: "미리보기" }),
            h("div", { class: "preview-tools" }, p.buttons.concat([
                h("label", { class: "choices" }, [lineToggle, " 경계선 보이기"]),
                p.zoomLabel
            ])),
            p.error,
            p.scroll,
            h("p", { class: "preview-legend", text: legend }),
            renderQuestions(f, db)
        ]);
        setZoomButtons(f, false);
        return sec;
    }

    function setZoomButtons(f, on) {
        f.preview.buttons.forEach(function (b) { b.disabled = !on; });
    }

    function renderQuestions(f, db) {
        function group(name, legend, options, key) {
            const fs = h("fieldset", { class: "question" }, [h("legend", { text: legend })]);
            const box = h("div", { class: "choices" });
            options.forEach(function (o) {
                const input = h("input", {
                    type: "radio", name: name, value: o, checked: f.answers[key] === o,
                    onchange: function () { if (input.checked) { f.answers[key] = o; persist(f); updateChecklist(); } }
                });
                add(box, h("label", null, [input, " " + o]));
            });
            add(fs, box);
            return fs;
        }
        const q1 = db
            ? group("q-db-" + f.key, "1. 노란 선 아래가 데이터 바(글자·눈금 띠)가 맞습니까?", ["예, 맞음", "아니오, 다름", "잘 모르겠음"], "databar")
            : group("q-db-" + f.key, "1. 선이 없습니다. 이미지 아래쪽에 데이터 바(글자·눈금 띠)가 있습니까?", ["없음", "있음", "잘 모르겠음"], "databar");
        const q2 = group("q-img-" + f.key, "2. 이미지가 장비에서 보던 모습과 같습니까(뒤집힘·깨짐·줄무늬 없음)?", ["예, 같음", "아니오, 다름"], "image");
        const note = h("input", { type: "text", autocomplete: "off", name: "q-note-" + f.key, value: f.answers.imageNote || "", oninput: function () { f.answers.imageNote = note.value; persist(f); updateChecklist(); } });
        add(q2, h("label", { class: "field" }, ["다르면 어떻게 다른지(예: 위아래 뒤집힘, 가로 줄무늬, 너무 어두움)", note]));
        return h("div", { class: "questions" }, [q1, q2, h("p", { class: "hint", text: "답은 \"선택한 줄 복사\"에도 함께 들어갑니다. 손으로 옮겨 적을 때도 함께 적어 주세요." })]);
    }

    function ensurePreview(f) {
        const p = f.preview;
        if (!p || p.state !== "idle") return;
        loadPreview(f, PREVIEW_MAX, false);
    }

    async function loadPreview(f, max, hires) {
        const p = f.preview;
        p.state = "loading";
        p.error.hidden = true;
        if (!p.data) { p.msg.hidden = false; p.msg.textContent = "미리보기를 만드는 중입니다. 큰 파일은 몇 초 걸립니다."; }
        setZoomButtons(f, false);
        try {
            const res = await api("/api/preview?id=" + encodeURIComponent(f.id) + "&max=" + max);
            const buf = await res.arrayBuffer();
            const data = PG.parsePreview(buf);
            drawPreview(f, data);
            p.hires = hires;
            p.state = "ok";
        } catch (err) {
            p.state = p.data ? "ok" : "error";
            if (err.status === 410) {
                // 서버가 원본 바이트를 내렸다. 받아 둔 미리보기가 있으면 그대로 쓰고 더 받지 않는다.
                f.previewDropped = true;
                p.hires = true;
                if (p.data) say(f, "원본을 메모리에서 내려 더 선명한 미리보기는 받을 수 없습니다. 같은 파일을 다시 열면 됩니다.");
                else showPreviewGone(f);
                renderNav();
            } else {
                showPreviewError(f, err.message);
            }
        }
        setZoomButtons(f, !!p.data);
        if (p.data) applyZoom(f);
    }

    /** 원본을 메모리에서 내려 미리보기를 받을 수 없을 때. */
    function showPreviewGone(f) {
        const p = f.preview;
        if (!p) return;
        p.state = "gone";
        clear(p.error);
        add(p.error, [
            h("h4", { text: DROPPED_NOTE }),
            h("p", { text: "장비 정보와 \"옮겨 적을 줄\"은 그대로 볼 수 있습니다." }),
            btn("TIFF 열기", function () { ui.files.click(); }, "btn-small btn-primary")
        ]);
        p.error.classList.remove("notice-err");
        p.error.hidden = false;
        if (!p.data) p.msg.textContent = "미리보기 내림";
    }

    function showPreviewError(f, message) {
        const p = f.preview;
        clear(p.error);
        p.error.classList.add("notice-err");
        add(p.error, [
            h("h4", { text: "미리보기를 보여 줄 수 없습니다." }),
            h("span", { class: "quote", text: message }),
            h("p", { text: "이 문장도 옮겨 적어 주세요. 장비 정보와 \"옮겨 적을 줄\"은 그대로 볼 수 있습니다." }),
            btn("다시 시도", function () { f.preview.state = "idle"; ensurePreview(f); }, "btn-small")
        ]);
        p.error.hidden = false;
        if (!p.data) p.msg.textContent = "미리보기 없음";
    }

    function drawPreview(f, data) {
        const p = f.preview;
        const c = p.canvas;
        c.width = data.width;
        c.height = data.height;
        const ctx = c.getContext("2d");
        if (!ctx) throw new Error("이 브라우저에서 그림판(canvas)을 쓸 수 없습니다. Edge나 Chrome으로 열어 주세요.");
        const img = ctx.createImageData(data.width, data.height);
        const out = img.data;
        const px = data.pixels;
        for (let i = 0, j = 0; i < px.length; i++, j += 4) {
            const v = px[i];
            out[j] = v; out[j + 1] = v; out[j + 2] = v; out[j + 3] = 255;
        }
        ctx.putImageData(img, 0, 0);
        p.data = data;
        const dec = f.report.decode || {};
        p.origW = typeof dec.width === "number" ? dec.width : Math.round(data.width * data.scale);
        p.origH = typeof dec.height === "number" ? dec.height : Math.round(data.height * data.scale);
        p.msg.hidden = true;
        p.stage.hidden = false;
        placeLine(f);
    }

    function placeLine(f) {
        const p = f.preview;
        if (!p.db || !p.origH) { p.line.hidden = true; return; }
        const pct = Math.max(0, Math.min(100, (p.db.row / p.origH) * 100));
        p.line.style.top = pct + "%";
        p.tag.textContent = "▼ 이 선 아래: 데이터 바 추정 (" + p.db.row + "행부터 " + p.db.height + "행)";
        p.tag.classList.toggle("db-tag-below", pct < 12);
        if (pct < 12) p.tag.textContent = "▲ 이 선 아래: 데이터 바 추정 (" + p.db.row + "행부터 " + p.db.height + "행)";
        p.line.hidden = !p.showLine;
    }

    function applyZoom(f) {
        const p = f.preview;
        if (!p.data) return;
        if (p.mode === "fit") {
            // 숨은 카드는 폭이 0이다. 다시 보일 때(select) 맞춘다.
            if (!p.scroll.clientWidth) return;
            // 데이터 바 경계까지 한 번에 보이도록 가로·세로 모두 창 안에 맞춘다(키우지는 않는다).
            const availW = Math.max(50, p.scroll.clientWidth - 2);
            const availH = Math.max(120, Math.floor(window.innerHeight * 0.72) - 4);
            p.scale = Math.min(availW / p.origW, availH / p.origH, 1);
        }
        const w = Math.max(1, Math.round(p.origW * p.scale));
        p.canvas.style.width = w + "px";
        p.canvas.style.height = Math.max(1, Math.round(p.origH * p.scale)) + "px";
        // 미리보기 1화소가 화면 2화소보다 크게 보이면 흐리지 않게 계단으로 그린다
        p.stage.classList.toggle("pixelated", w / p.data.width > 2);
        let label = "배율 " + PG.fmt6(Math.round(p.scale * 1000) / 10) + "% (원본 화소 기준)";
        if (p.mode === "fit") label += " · 화면에 맞춤";
        if (p.data.scale > 1 && w / p.data.width > 1.01) label += " · 미리보기는 원본을 1/" + PG.fmt6(p.data.scale) + "로 줄인 것";
        p.zoomLabel.textContent = label;
    }

    function zoomBy(f, factor) {
        const p = f.preview;
        if (!p.data) return;
        p.mode = "manual";
        p.scale = Math.max(0.02, Math.min(8, p.scale * factor));
        applyZoom(f);
        maybeHires(f);
    }

    function zoomOne(f) {
        const p = f.preview;
        if (!p.data) return;
        p.mode = "manual";
        p.scale = 1;
        applyZoom(f);
        maybeHires(f);
    }

    function maybeHires(f) {
        const p = f.preview;
        if (p.hires || p.state === "loading" || p.data.scale <= 1) return;
        if (p.scale * p.data.scale <= 1.01) return;
        const longSide = Math.max(p.origW, p.origH);
        const max = Math.min(HIRES_MAX, longSide);
        if (max <= Math.max(p.data.width, p.data.height)) { p.hires = true; return; }
        say(f, "더 선명한 미리보기를 받는 중입니다.");
        loadPreview(f, max, true).then(function () {
            if (longSide > HIRES_MAX) say(f, "원본이 커서 긴 변 " + HIRES_MAX + "화소까지 보여 줍니다.");
        });
    }

    let resizeTimer = null;
    window.addEventListener("resize", function () {
        if (resizeTimer) clearTimeout(resizeTimer);
        resizeTimer = setTimeout(function () {
            state.files.forEach(function (f) { if (f.preview && f.preview.mode === "fit" && f.preview.data) applyZoom(f); });
        }, 150);
    });

    // ── CD 찾기 ──
    function renderCdBlock(f) {
        const r = f.report;
        const sec = h("section", { class: "block block-cd", "aria-labelledby": "cd-title-" + f.key });
        const value = h("input", { type: "text", class: "num", autocomplete: "off", placeholder: "예: 512.3", inputmode: "decimal", id: "cd-v-" + f.key });
        const unit = h("select", { id: "cd-u-" + f.key }, [h("option", { value: "nm", text: "nm" }), h("option", { value: "um", text: "µm" })]);
        const tol = h("input", { type: "text", class: "num short", autocomplete: "off", value: "0.5", inputmode: "decimal", id: "cd-t-" + f.key });
        const go = h("button", { type: "submit", class: "btn btn-primary", text: "장비 정보에서 찾기" });
        const out = h("div", { "aria-live": "polite" });
        const form = h("form", { class: "cd-form", novalidate: "" }, [
            h("label", { class: "field", htmlFor: "cd-v-" + f.key }, ["알고 있는 CD 값", value]),
            h("label", { class: "field", htmlFor: "cd-u-" + f.key }, ["단위", unit]),
            h("label", { class: "field", htmlFor: "cd-t-" + f.key }, ["허용 오차(%)", tol]),
            go
        ]);
        form.addEventListener("submit", function (e) {
            e.preventDefault();
            searchNumber(f, value, unit.value, tol, out, go);
        });
        add(sec, [
            h("h3", { class: "block-title", id: "cd-title-" + f.key, text: "CD 찾기" }),
            h("p", { class: "section-lead", text: "알고 있는 CD 값(장비 화면이나 측정 기록의 값)을 넣으면 장비 정보에서 그 숫자가 든 줄을 찾습니다. CD는 이미지에 그려져 있지 않고 장비 정보 안에만 있습니다." }),
            form, out
        ]);

        // 이름으로 찾은 CD 후보
        const cd = r.cd_candidates || { items: [] };
        add(sec, h("h4", { class: "subhead", text: "이름으로 찾은 CD 후보 줄 (" + (cd.total || 0) + "개" + (cd.truncated ? ", 앞의 " + cd.limit + "개만 보임" : "") + ")" }));
        if (!cd.items || !cd.items.length) {
            add(sec, h("p", { class: "hint", text: "항목 이름에 CD가 든 줄이 없습니다. 위에서 숫자로 찾아 보거나, \"장비 정보 전체 텍스트\"에서 직접 찾아 주세요." }));
        } else {
            const ul = h("ul", { class: "result-list" });
            cd.items.forEach(function (c) {
                const copy = PG.metaLineCopy(c.section, c.raw_line) || c.raw_line;
                add(ul, h("li", null, resultButton(f, copy, [
                    c.tag_name + "(" + c.tag + ") " + c.location + " " + c.line + "번째 줄 · 찾은 까닭: " + c.reason
                ], "CD 후보 줄에서 고름", true)));
            });
            add(sec, ul);
        }
        add(sec, h("p", { class: "hint hint-strong", text: "찾은 줄을 누르면 \"옮겨 적을 줄\"의 1번 CD 자리가 그 줄로 바뀝니다. CD 숫자는 다른 값으로 바꿔 적어도 됩니다(항목 이름과 형식만 필요합니다). 찾은 줄이 없으면 1번 줄의 [찾지 못함으로 적기]를 눌러 주세요." }));
        return sec;
    }

    /** 찾기 결과 단추. isCd면 누를 때 CD 자리(1번 줄)를 그 줄로 바꾼다. */
    function resultButton(f, copy, subs, label, isCd) {
        const b = h("button", {
            type: "button", class: "result", "data-copy": copy,
            "aria-label": copy + (isCd ? " — 눌러서 CD 줄(1번)로 넣기" : " — 눌러서 옮겨 적을 줄에 추가"),
            onclick: function () { const msg = addLine(f, copy, label, isCd); setStatus(msg); }
        }, [
            h("span", null, [h("span", { class: "result-line", text: copy })].concat(subs.map(function (s) { return h("span", { class: "result-sub", text: s }); }))),
            h("span", { class: "chip chip-add" }, [
                h("span", { class: "when-new", text: isCd ? "+ CD 줄(1번)로 넣기" : "+ 옮겨 적을 줄에 추가" }),
                h("span", { class: "when-added", text: "✓ 추가됨" })
            ])
        ]);
        return b;
    }

    async function searchNumber(f, valueInput, unit, tolInput, out, go) {
        clear(out);
        const v = PG.parseUserNumber(valueInput.value);
        if (v === null) {
            add(out, h("p", { class: "notice notice-err", role: "alert", text: "CD 값을 숫자로 넣어 주세요. 예: 512.3 (0보다 큰 수)" }));
            valueInput.focus();
            return;
        }
        let tol = PG.parseUserNumber(tolInput.value);
        if (String(tolInput.value).trim() === "0") tol = 0;
        if (tol === null || tol > 100) {
            add(out, h("p", { class: "notice notice-err", role: "alert", text: "허용 오차는 0~100 사이의 숫자(%)로 넣어 주세요. 보통 0.5면 됩니다." }));
            tolInput.focus();
            return;
        }
        go.disabled = true;
        add(out, h("p", { class: "hint", text: "찾는 중입니다…" }));
        try {
            const s = await apiJson("/api/search-number", {
                method: "POST",
                headers: { "Content-Type": "application/json" },
                body: JSON.stringify({ id: f.id, value: v, unit: unit, tolerance_percent: tol })
            });
            clear(out);
            const unitLabel = unit === "um" ? "µm" : unit;
            const matches = s.matches || [];
            add(out, h("h4", { class: "subhead", text: PG.fmt6(v) + " " + unitLabel + "(허용 오차 " + PG.fmt6(tol) + "%)이 든 줄: " + (s.total || 0) + "개" + (s.truncated ? " (앞의 " + matches.length + "개만 보임)" : "") }));
            if (!matches.length) {
                add(out, h("div", { class: "notice" }, [
                    h("p", { text: "맞는 줄이 없습니다." }),
                    h("ul", null, [
                        h("li", { text: "단위를 바꿔(nm ↔ µm) 다시 찾거나 허용 오차를 1~2%로 늘려 보세요." }),
                        h("li", { text: "그래도 없으면 이 TIFF에는 CD가 저장되지 않은 것일 수 있습니다. '숫자로 찾지 못함'이라고 적어 주세요." })
                    ])
                ]));
            } else {
                const ul = h("ul", { class: "result-list" });
                matches.forEach(function (m) {
                    const copy = PG.matchCopy(m);
                    add(ul, h("li", null, resultButton(f, copy, [
                        "맞은 해석: " + m.interpretation + " · 오차 " + PG.fmtPercent(m.relative_error),
                        "위치: " + or(get(m, ["source", "label"]), "")
                    ], "CD 숫자 찾기에서 고름", true)));
                });
                add(out, ul);
                const usedPx = matches.some(function (m) { return /픽셀/.test(String(m.interpretation)); });
                if (usedPx && typeof s.pixel_nm === "number") add(out, h("p", { class: "hint", text: "픽셀 수로 읽는 해석에는 픽셀 크기 " + PG.fmt6(s.pixel_nm) + " nm/px(가로)를 썼습니다." }));
            }
            markAdded(f);
        } catch (err) {
            clear(out);
            add(out, h("div", { class: "notice notice-err", role: "alert" }, [h("p", { text: err.message })]));
        }
        go.disabled = false;
    }

    // ── 잠정 해석 ──
    function itemsOf(r, group) {
        return (get(r, ["facts", "items"]) || []).filter(function (it) { return it.group === group; });
    }

    function itemNode(f, it) {
        const kids = [h("span", { class: "mono", text: it.copy || (it.label + "=" + it.raw) })];
        const sub = [];
        if (it.label) sub.push(it.label);
        if (it.note) sub.push(it.note);
        if (it.source && it.source.label) sub.push(it.source.label);
        kids.push(h("span", { class: "sub", text: sub.join(" · ") }));
        return h("li", null, kids);
    }

    function itemsList(f, items, empty) {
        if (!items.length) return h("span", { class: "sub", text: empty || "장비 정보에 없음" });
        const ul = h("ul");
        items.forEach(function (it) { add(ul, itemNode(f, it)); });
        return ul;
    }

    function renderFacts(f) {
        const r = f.report;
        const facts = r.facts || {};
        const cs = facts.case || {};
        const px = facts.pixel || {};
        const tbody = h("tbody");
        function row(k, v) {
            add(tbody, h("tr", null, [h("th", { scope: "row", text: k }), h("td", null, v)]));
        }

        row("빔", [h("strong", { text: or(get(facts, ["beam", "label"]), "알 수 없음") }), itemsList(f, itemsOf(r, "빔 종류"))]);

        const tilt = cs.stage_tilt;
        if (tilt) {
            const likely = tilt.unit === "radians" ? "라디안으로 읽은 " + PG.fmtDeg(tilt.degrees)
                : tilt.unit === "degrees" ? "도로 읽은 " + PG.fmtDeg(tilt.degrees)
                    : "정하지 못함(장비 화면의 각도와 견주어 주세요)";
            row("스테이지 기울기", [
                h("ul", null, [
                    h("li", null, ["원문값: ", h("span", { class: "mono", text: or(get(cs, ["tilt_source", "raw_line"]), PG.fmt6(tilt.raw)) }), h("span", { class: "sub", text: or(get(cs, ["tilt_source", "label"]), "") })]),
                    h("li", { text: "라디안으로 읽으면 " + PG.fmtDeg(tilt.degrees_if_radians) }),
                    h("li", { text: "도로 읽으면 " + PG.fmtDeg(tilt.degrees_if_degrees) }),
                    h("li", null, [h("strong", { text: "그럴듯한 쪽: " + likely })])
                ]),
                h("span", { class: "sub", text: "같은 묶음의 다른 줄:" }),
                itemsList(f, itemsOf(r, "스테이지 기울기"))
            ]);
        } else {
            row("스테이지 기울기", [h("strong", { text: "없음" }), itemsList(f, itemsOf(r, "스테이지 기울기"))]);
        }

        const reasons = h("ul");
        (cs.reasons || []).forEach(function (x) { add(reasons, h("li", { text: x })); });
        row("CASE", [h("strong", { text: or(cs.label, "판단 불가") }), " ", chip("잠정", "chip-prov"), reasons]);
        row("기울기 보정", itemsList(f, itemsOf(r, "기울기 보정")));
        row("스캔 회전", itemsList(f, itemsOf(r, "스캔 회전")));

        const pxKids = [];
        if (typeof px.width_nm === "number") {
            pxKids.push(h("strong", { text: "가로 " + PG.fmt6(px.width_nm) + " nm/px · 세로 " + PG.fmt6(px.height_nm, "없음") + " nm/px" }));
            if (px.width_from_hfw) pxKids.push(h("span", { class: "sub", text: "가로 픽셀 크기는 HFW ÷ 가로 화소 수로 계산한 값입니다." }));
        } else {
            pxKids.push(h("strong", { text: "없음" }));
        }
        pxKids.push(itemsList(f, itemsOf(r, "픽셀 크기")));
        (px.notes || []).forEach(function (n) { pxKids.push(h("span", { class: "sub", text: "· " + n })); });
        row("픽셀 크기·시야", pxKids);

        const hc = px.hfw_check;
        if (hc) {
            const verdict = hc.consistent
                ? h("span", { class: "verdict-ok", text: "맞음 ✓" })
                : h("span", { class: "verdict-bad", text: "맞지 않음 ✗" });
            row("픽셀 크기와 HFW", [
                verdict,
                h("span", { class: "sub", text: "픽셀 폭 " + PG.fmt6(hc.pixel_width_m * 1e9) + " nm × 가로 화소 " + hc.resolution_x + (hc.resolution_from_tiff ? "(TIFF 폭)" : "(ResolutionX)") + " = " + PG.fmt6(hc.product_m * 1e6) + " µm" }),
                h("span", { class: "sub", text: "HFW " + PG.fmt6(hc.hfw_m * 1e6) + " µm · 차이 " + PG.fmtPercent(hc.relative_difference) })
            ]);
        } else {
            row("픽셀 크기와 HFW", h("span", { class: "sub", text: "견줄 값(픽셀 폭, HFW)이 모자라 확인하지 못했습니다." }));
        }
        row("해상도", itemsList(f, itemsOf(r, "해상도")));
        const db = r.databar || {};
        row("데이터 바", [
            h("strong", { text: or(db.summary, "알 수 없음") }),
            db.meta_note ? h("span", { class: "sub", text: "장비 정보: " + db.meta_note }) : null,
            db.pixel && db.pixel.note ? h("span", { class: "sub", text: "화소: " + db.pixel.note }) : null,
            itemsList(f, itemsOf(r, "데이터 바"), "")
        ]);
        row("촬영 일시", itemsList(f, itemsOf(r, "일시")));
        row("장비", itemsList(f, itemsOf(r, "장비")));
        row("가속 전압·빔 전류·검출기", itemsList(f, itemsOf(r, "촬영 조건")));
        const userKids = [itemsList(f, itemsOf(r, "사용자 문구"))];
        if (facts.user_text_unicode_decoded) userKids.push(h("span", { class: "sub", text: "UserTextUnicode를 풀면: " + facts.user_text_unicode_decoded }));
        row("사용자 문구", userKids);

        const dec = r.decode || {};
        if (dec.ok) {
            const parts = [dec.width + "x" + dec.height, "파일 " + dec.file_bits + "비트", "최솟값 " + dec.min + " · 최댓값 " + dec.max];
            if (dec.palette) parts.push(dec.palette_gray ? "회색 팔레트" : "색 팔레트");
            if (dec.rgb) parts.push(dec.rgb_gray ? "RGB(회색)" : "RGB");
            if (dec.white_is_zero) parts.push("WhiteIsZero(밝기 뒤집어 읽음)");
            if (get(dec, ["window", "applied"])) parts.push("미리보기는 " + dec.window.lo_percent + "~" + dec.window.hi_percent + " 백분위(" + dec.window.lo + "~" + dec.window.hi + ")로 8비트화");
            row("화소", [h("span", { text: parts.join(" · ") })].concat((dec.notes || []).map(function (n) { return h("span", { class: "sub", text: "· " + n }); })));
        } else {
            row("화소", h("div", { class: "notice notice-err" }, [
                h("p", { text: "화소를 읽지 못했습니다" + (dec.error_kind ? "(" + dec.error_kind + ")" : "") + "." }),
                h("span", { class: "quote", text: or(dec.error, "까닭 모름") }),
                h("p", { text: "이 문장도 옮겨 적어 주세요." })
            ]));
        }

        return h("section", { class: "block block-facts", "aria-labelledby": "fx-title-" + f.key }, [
            h("h3", { class: "block-title", id: "fx-title-" + f.key }, ["잠정 해석 ", chip("잠정", "chip-prov")]),
            h("table", { class: "facts" }, tbody),
            h("p", { class: "provisional-note", text: "공개 자료를 기준으로 한 잠정 해석입니다. " + PG.UNIT_NOTE + " 장비 화면의 값과 다르면 그 값을 적어 주세요." })
        ]);
    }

    // ── 접어 둔 상세 ──
    function renderDetails(f) {
        const r = f.report;
        const wrap = h("section", { class: "block block-details", "aria-label": "상세 정보" });
        const fei = (r.meta_blocks || []).filter(PG.isFeiBlock);
        const others = (r.meta_blocks || []).filter(function (b) { return !PG.isFeiBlock(b); });
        const unknown = (r.tags || []).filter(function (t) { return t.name === "알 수 없음"; });

        add(wrap, lazyDetails("TIFF 구조 (쪽 " + (get(r, ["tiff", "pages"]) || []).length + "개 · 태그 " + (r.tags || []).length + "개)", function () { return renderStructure(f); }));
        add(wrap, lazyDetails("장비 정보 전체 텍스트 (" + (fei.length ? fei.map(function (b) { return b.tag_name + " " + (b.kind_code === "base64_xml" ? "base64 XML" : b.total_lines + "줄"); }).join(", ") : PG.feiStatus(r) === "empty" ? "빈 태그" : "없음") + ")", function () {
            if (!fei.length && PG.feiStatus(r) === "empty") return h("p", { text: "FEI 장비 정보 태그가 비어 있어 보일 글이 없습니다(Slice&View 슬라이스 영상 등)." });
            if (!fei.length) return h("p", { text: "FEI 장비 정보 태그(34682, 34680)가 없습니다." });
            return h("div", null, fei.map(function (b) { return renderMetaBlock(f, b); }));
        }));
        add(wrap, lazyDetails("그 밖의 텍스트·알 수 없는 태그 (텍스트 " + others.length + "개 · 알 수 없는 태그 " + unknown.length + "개)", function () {
            const box = h("div");
            if (!others.length && !unknown.length) add(box, h("p", { text: "그 밖의 텍스트 태그나 알 수 없는 태그가 없습니다." }));
            others.forEach(function (b) { add(box, renderMetaBlock(f, b)); });
            if (unknown.length) {
                add(box, h("h4", { class: "subhead", text: "알 수 없는 태그" }));
                const tb = h("tbody");
                unknown.forEach(function (t) {
                    const copy = "[태그 " + t.tag + "] " + t.type + " x" + t.count + " = " + t.preview;
                    add(tb, h("tr", null, [
                        h("td", { text: t.tag }), h("td", { text: t.type }), h("td", { text: t.count }),
                        h("td", { class: "mono", text: t.preview }),
                        h("td", null, btn("줄에 추가", function () { setStatus(addLine(f, copy, "알 수 없는 태그")); }, "btn-small", { "aria-label": "태그 " + t.tag + "를 옮겨 적을 줄에 추가" }))
                    ]));
                });
                add(box, h("div", { class: "table-scroll" }, h("table", { class: "grid-table" }, [
                    h("thead", null, h("tr", null, ["번호", "형식", "개수", "값 미리보기", ""].map(function (x) { return h("th", { scope: "col", text: x }); }))), tb
                ])));
            }
            return box;
        }));
        return wrap;
    }

    function lazyDetails(title, build) {
        const body = h("div", { class: "more-body" });
        const d = h("details", { class: "more" }, [h("summary", { text: title }), body]);
        let built = false;
        d.addEventListener("toggle", function () {
            if (d.open && !built) {
                built = true;
                add(body, build());
            }
        });
        return d;
    }

    function renderStructure(f) {
        const r = f.report;
        const t = r.tiff || {};
        const box = h("div");
        add(box, h("p", null, [h("strong", { text: "TIFF 구조: " }), h("span", { class: "mono", text: or(t.structure_line, "") })]));
        add(box, h("p", { class: "hint", text: or(t.format, "") + " · " + or(t.byte_order, "") + "(" + or(t.byte_order_label, "") + ") · 파일 크기 " + PG.fmtBytes(get(r, ["file", "size"])) + " · 분석 대상: " + ((t.main_page || 0) + 1) + "쪽" }));
        const ptb = h("tbody");
        (t.pages || []).forEach(function (p) {
            const layout = p.layout || {};
            add(ptb, h("tr", { class: p.index === t.main_page ? "main-row" : null }, [
                h("td", { text: p.label + (p.index === t.main_page ? " (분석 대상)" : "") }),
                h("td", { text: p.width + "x" + p.height }),
                h("td", { text: (p.bits || []).join(",") + "비트 × " + p.samples }),
                h("td", { text: p.photometric }),
                h("td", { text: p.compression }),
                h("td", { text: p.layout_label + (layout.kind === "tiles" ? " (" + layout.tile_width + "x" + layout.tile_length + ")" : "") }),
                h("td", { text: p.thumbnail ? "썸네일" : "" }),
                h("td", { text: p.tag_count }),
                h("td", { text: (p.children || []).join(", ") })
            ]));
        });
        add(box, h("h4", { class: "subhead", text: "쪽 목록" }));
        add(box, h("div", { class: "table-scroll" }, h("table", { class: "grid-table" }, [
            h("thead", null, h("tr", null, ["쪽", "크기", "비트×샘플", "색 해석", "압축", "배치", "썸네일", "태그 수", "하위 IFD"].map(function (x) { return h("th", { scope: "col", text: x }); }))), ptb
        ])));
        const ttb = h("tbody");
        (r.tags || []).forEach(function (tg) {
            add(ttb, h("tr", null, [
                h("td", { text: tg.tag }), h("td", { text: tg.name }), h("td", { text: tg.type + "(" + tg.type_code + ")" }),
                h("td", { text: tg.count }), h("td", { class: "mono", text: tg.preview }), h("td", { text: or(tg.problem, "") })
            ]));
        });
        add(box, h("h4", { class: "subhead", text: "태그 표 (분석 대상 쪽)" }));
        add(box, h("div", { class: "table-scroll" }, h("table", { class: "grid-table" }, [
            h("thead", null, h("tr", null, ["번호", "이름", "형식", "개수", "값 미리보기", "문제"].map(function (x) { return h("th", { scope: "col", text: x }); }))), ttb
        ])));
        return box;
    }

    function renderMetaBlock(f, b) {
        const box = h("div", { class: "meta-block" });
        const title = b.location + " · 태그 " + b.tag + "(" + b.tag_name + ") · " + b.kind + " · " + b.encoding + " · " + b.total_lines + "줄"
            + (b.lines_truncated ? " (앞의 " + b.lines.length + "줄만 보임)" : "")
            + (b.value_truncated ? " · 값이 길어 잘림" : "")
            + (b.replaced ? " · 읽지 못한 글자 " + b.replaced + "개를 바꿈" : "");
        add(box, h("h4", { text: title }));
        const base64 = b.kind_code === "base64_xml";
        if (base64) {
            add(box, h("p", { class: "hint", text: typeof b.decoded_xml === "string"
                ? "이 블록은 base64로 인코딩한 XML 한 줄입니다(INI가 아님). 아래에서 풀어 쓴 XML을 볼 수 있습니다. 원문 줄은 그대로 남겨 둡니다."
                : "이 블록은 base64로 인코딩한 XML로 보이지만 풀지 못했습니다. 원문 줄만 보입니다." }));
            if (typeof b.decoded_xml === "string") {
                const xml = PG.breakXmlTags(b.decoded_xml);
                const xmlLines = xml.split(/\r\n|\r|\n/);
                add(box, h("details", { class: "more" }, [
                    h("summary", { text: "풀어 쓴 XML 보기 (" + xmlLines.length + "줄, 읽기 좋게 태그마다 줄을 나눔)" }),
                    h("pre", { class: "xml-text", text: xml })
                ]));
            }
        }
        const filterId = "flt-" + f.key + "-" + b.index;
        const filter = h("input", { type: "search", id: filterId, autocomplete: "off", placeholder: "예: Tilt, Pixel, CD" });
        const count = h("span", { class: "hint", "aria-live": "polite" });
        add(box, h("div", { class: "meta-tools" }, [h("label", { class: "field", htmlFor: filterId }, ["글자로 거르기", filter]), count]));
        const list = h("div", { class: "meta-lines", role: "group", "aria-label": b.tag_name + " 줄 목록" });
        const sections = [];
        b.lines.forEach(function (l) {
            const s = String(l.text).trim();
            if (s.charAt(0) === "[" && s.indexOf("]") > 0) sections.push({ name: l.section || s, n: l.n });
        });
        if (sections.length) {
            const jump = h("div", { class: "jump", role: "group", "aria-label": "구역 바로가기" }, [h("span", { class: "hint", text: "구역 바로가기:" })]);
            sections.forEach(function (s) {
                add(jump, btn(s.name, function () {
                    if (filter.value) { filter.value = ""; draw(); }
                    const row = list.querySelector('[data-n="' + s.n + '"]');
                    if (row) {
                        list.scrollTop = row.offsetTop - list.offsetTop;
                        setRoving(row);
                        row.focus();
                        flash(row);
                    }
                }, "btn-small"));
            });
            add(box, jump);
        }
        add(box, h("p", { class: "hint", text: "줄을 누르면(또는 Enter) \"옮겨 적을 줄\"에 추가됩니다. ↑↓ 키로 줄을 옮겨 다닙니다." }));
        add(box, list);

        function setRoving(row) {
            const cur = list.querySelector('[tabindex="0"]');
            if (cur && cur !== row) cur.tabIndex = -1;
            row.tabIndex = 0;
        }
        function draw() {
            clear(list);
            const lines = PG.filterLines(b.lines, filter.value);
            const frag = document.createDocumentFragment();
            let first = true;
            lines.forEach(function (l) {
                // base64 한 줄은 옮겨 적을 값이 아니라서 누를 수 없게 하고, 앞부분만 보인다.
                const copy = base64 ? null : PG.metaLineCopy(l.section, l.text);
                const s = String(l.text).trim();
                const isSec = s.charAt(0) === "[" && s.indexOf("]") > 0;
                const shown = base64 && s.length > 120 ? s.slice(0, 120) + " … (base64 " + s.length + "글자)" : l.text;
                const row = h("button", {
                    type: "button", class: "mline" + (isSec ? " sec" : "") + (copy ? "" : " blank"),
                    "data-n": l.n, tabIndex: first ? 0 : -1,
                    "aria-label": copy ? l.n + "번째 줄 " + l.text + " — 눌러서 옮겨 적을 줄에 추가" : base64 ? l.n + "번째 줄(base64 원문)" : l.n + "번째 줄(빈 줄)"
                }, [h("span", { class: "n", text: l.n }), h("span", { class: "t", text: shown === "" ? " " : shown })]);
                if (copy) row.setAttribute("data-copy", copy);
                first = false;
                frag.appendChild(row);
            });
            list.appendChild(frag);
            count.textContent = filter.value ? lines.length + "줄이 맞습니다." : "";
            markAdded(f);
        }
        list.addEventListener("click", function (e) {
            const row = e.target.closest ? e.target.closest(".mline") : null;
            if (!row) return;
            setRoving(row);
            const copy = row.getAttribute("data-copy");
            if (!copy) return;
            setStatus(addLine(f, copy, "장비 정보 " + row.getAttribute("data-n") + "번째 줄"));
        });
        list.addEventListener("keydown", function (e) {
            const row = e.target.closest ? e.target.closest(".mline") : null;
            if (!row) return;
            let next = null;
            if (e.key === "ArrowDown") next = row.nextElementSibling;
            else if (e.key === "ArrowUp") next = row.previousElementSibling;
            else if (e.key === "Home") next = list.firstElementChild;
            else if (e.key === "End") next = list.lastElementChild;
            if (next) { e.preventDefault(); setRoving(next); next.focus(); }
        });
        let timer = null;
        filter.addEventListener("input", function () {
            if (timer) clearTimeout(timer);
            timer = setTimeout(draw, 150);
        });
        draw();
        return box;
    }

    // ── 점검표 ──
    function updateChecklist() {
        const real = state.files.filter(function (f) { return f.report && !get(f.report, ["file", "synthetic"]); });
        const synth = state.files.filter(function (f) { return f.report && get(f.report, ["file", "synthetic"]); }).length;
        const unpicked = real.filter(function (f) { return !f.answers.userCase; });
        ["case1", "case2"].forEach(function (code) {
            const el = document.getElementById(code === "case1" ? "ck-case1" : "ck-case2");
            // 사용자가 카드 맨 위에서 고른 CASE를 기준으로 센다(프로그램 판정은 잠정이라 쓰지 않는다).
            const hits = real.filter(function (f) { return f.answers.userCase === code; });
            if (hits.length) {
                el.textContent = "연 파일(사용자가 고른 " + PG.caseShort(code) + "): " + hits.map(function (f) {
                    const prog = get(f.report, ["facts", "case", "code"]);
                    return fileLabel(f) + (prog === code ? "" : " (프로그램 잠정 판정: " + PG.caseShort(prog) + ")");
                }).join(", ");
                el.classList.add("ok");
            } else if (unpicked.length) {
                el.textContent = "아직 CASE를 고르지 않은 파일: " + unpicked.map(fileLabel).join(", ") + " (카드 맨 위에서 고르세요)";
                el.classList.remove("ok");
            } else {
                el.textContent = "아직 " + PG.caseShort(code) + "로 고른 실제 TIFF가 없습니다." + (synth ? " (합성 예시는 세지 않습니다)" : "");
                el.classList.remove("ok");
            }
        });
        const ul = clear(document.getElementById("ck-answers"));
        state.files.forEach(function (f) {
            if (!f.report) return;
            const a = f.answers;
            const parts = [];
            parts.push("데이터 바: " + (a.databar || "아직 답 없음"));
            parts.push("이미지: " + (a.image || "아직 답 없음") + (a.imageNote ? " (" + a.imageNote + ")" : ""));
            add(ul, h("li", { text: fileLabel(f) + (get(f.report, ["file", "synthetic"]) ? " [합성 예시]" : "") + " — " + parts.join(" / ") }));
        });
        updateTodo();
    }

    const CHECK_TEXT_IDS = ["ck-exe-text", "ck-cd-height", "ck-tilt1", "ck-tilt2", "ck-bartilt1", "ck-bartilt2"];
    const CHECK_RADIO_NAMES = ["ck-exe", "ck-browser", "ck-cd-pad"];

    /** 점검표에서 아직 답하지 않은 문항 수. */
    function remainingCount() {
        const v = function (id) { const el = document.getElementById(id); return el ? el.value.trim() : ""; };
        const ok = function (id) { const el = document.getElementById(id); return !!el && el.classList.contains("ok"); };
        const real = state.files.filter(function (f) { return f.report && !get(f.report, ["file", "synthetic"]); });
        return PG.countRemaining({
            exe: radioValue("ck-exe"), browser: radioValue("ck-browser"),
            case1: ok("ck-case1"), case2: ok("ck-case2"),
            preview: real.length > 0 && real.every(function (f) { return f.answers.databar && f.answers.image; }),
            cdHeight: v("ck-cd-height"), cdPad: radioValue("ck-cd-pad"),
            tilt1: v("ck-tilt1"), tilt2: v("ck-tilt2")
        });
    }

    /** 점검표에 적은 답의 개수(떠나기 확인용). */
    function checklistAnswered() {
        let n = 0;
        CHECK_TEXT_IDS.forEach(function (id) { const el = document.getElementById(id); if (el && el.value.trim()) n++; });
        CHECK_RADIO_NAMES.forEach(function (name) { if (radioValue(name)) n++; });
        return n;
    }

    function updateTodo() {
        const link = document.getElementById("todo-link");
        if (!link) return;
        const n = remainingCount();
        link.textContent = n > 0 ? "회사에서 확인해 올 것: " + n + "문항 남음" : "회사에서 확인해 올 것: 모두 답함 ✓";
        link.classList.toggle("is-done", n === 0);
    }

    function persistChecklist() {
        const saved = { text: {}, radio: {} };
        CHECK_TEXT_IDS.forEach(function (id) { const el = document.getElementById(id); if (el) saved.text[id] = el.value; });
        CHECK_RADIO_NAMES.forEach(function (name) { saved.radio[name] = radioValue(name); });
        storageSet("pg-checklist", JSON.stringify(saved));
    }

    function restoreChecklist() {
        const raw = storageGet("pg-checklist");
        if (!raw) return;
        let saved = null;
        try { saved = JSON.parse(raw); } catch (e) { return; }
        if (!saved || typeof saved !== "object") return;
        CHECK_TEXT_IDS.forEach(function (id) {
            const el = document.getElementById(id);
            const t = saved.text && saved.text[id];
            if (el && typeof t === "string") el.value = t;
        });
        CHECK_RADIO_NAMES.forEach(function (name) {
            const val = saved.radio && saved.radio[name];
            if (typeof val !== "string" || !val) return;
            const radios = document.querySelectorAll('input[name="' + name + '"]');
            for (let i = 0; i < radios.length; i++) if (radios[i].value === val) radios[i].checked = true;
        });
    }

    function radioValue(name) {
        const el = document.querySelector('input[name="' + name + '"]:checked');
        return el ? el.value : "";
    }

    function checklistText() {
        const v = function (id) { return document.getElementById(id).value.trim(); };
        const out = ["[회사에서 확인해 올 것]"];
        out.push("1. exe가 경고 없이 열렸나: " + (radioValue("ck-exe") || "답 없음") + (v("ck-exe-text") ? " / 경고 문구: " + v("ck-exe-text") : ""));
        out.push("2. 브라우저가 저절로 열렸나: " + (radioValue("ck-browser") || "답 없음"));
        out.push("3. CASE 1: " + document.getElementById("ck-case1").textContent);
        out.push("4. CASE 2: " + document.getElementById("ck-case2").textContent);
        const ans = document.querySelectorAll("#ck-answers li");
        out.push("5. 미리보기 확인:" + (ans.length ? "" : " 연 파일 없음"));
        for (let i = 0; i < ans.length; i++) out.push("   - " + ans[i].textContent);
        out.push("6. CD를 잰 높이: " + (v("ck-cd-height") || "답 없음"));
        out.push("7. 접합 쌍에서 CD는: " + (radioValue("ck-cd-pad") || "답 없음"));
        out.push("8. 장비 화면의 스테이지 기울기: CASE 1 " + (v("ck-tilt1") || "?") + "° / CASE 2 " + (v("ck-tilt2") || "?") + "°");
        out.push("   데이터 바의 tilt 글자: CASE 1 " + (v("ck-bartilt1") || "답 없음") + " / CASE 2 " + (v("ck-bartilt2") || "답 없음"));
        out.push("[파일마다 사용자가 아는 CASE / 프로그램 잠정 판정]");
        const withReport = state.files.filter(function (f) { return f.report; });
        if (!withReport.length) out.push("   - 연 파일 없음");
        withReport.forEach(function (f) {
            out.push("   - " + fileLabel(f) + (get(f.report, ["file", "synthetic"]) ? " [합성 예시]" : "") + ": "
                + PG.userCaseLabel(f.answers.userCase) + " / " + or(get(f.report, ["facts", "case", "label"]), "판단 불가") + "(잠정)");
        });
        out.push(PG.remainingLine(remainingCount()));
        return out.join("\n");
    }

    // ── 올리기 ──
    function enqueue(job) {
        state.queue = state.queue.then(job, job);
        return state.queue;
    }

    /** files: File 목록, folders: 폴더로 알려진 항목(끌어 놓기에서 찾은 것). */
    function addFiles(list, folders) {
        const files = Array.prototype.slice.call(list || []);
        if (!files.length) return;
        ui.files.value = "";
        const opened = state.files.filter(function (f) { return f.report && f.id !== null; }).length;
        const overLimit = opened + files.length > PREVIEW_LIMIT;
        if (overLimit) setStatus(PREVIEW_LIMIT_NOTE);
        enqueue(async function () {
            let ok = 0;
            let firstNew = null;
            for (let i = 0; i < files.length; i++) {
                const file = files[i];
                const prefix = files.length > 1 ? (i + 1) + "/" + files.length + " · " : "";
                if ((folders && folders.indexOf(file) >= 0) || PG.looksLikeFolder(file)) {
                    const ef = addFileEntry(null, file.name, null, FOLDER_REFUSED);
                    if (!firstNew) firstNew = ef;
                    renderNav();
                    continue;
                }
                if (file.size > MAX_UPLOAD) {
                    const ef = addFileEntry(null, file.name, null, "파일이 1 GiB보다 큽니다(" + PG.fmtBytes(file.size) + "). 이 프로그램은 1 GiB까지만 엽니다.");
                    if (!firstNew) firstNew = ef;
                    renderNav();
                    continue;
                }
                startWork(prefix + file.name + "(" + PG.fmtBytes(file.size) + ")을 읽고 확인하는 중입니다");
                let nf = null;
                try {
                    const v = await apiJson("/api/inspect", {
                        method: "POST",
                        headers: { "Content-Type": "application/octet-stream", "X-File-Name": encodeURIComponent(file.name) },
                        body: file
                    });
                    nf = addFileEntry(v.id, file.name, v.report, null);
                    if (!firstNew) firstNew = nf;
                    ok++;
                } catch (err) {
                    let message = err.message;
                    // 서버가 살아 있는데 보내지 못했으면 브라우저가 파일을 읽지 못한 것이다.
                    if (err.network && await serverAlive()) message = FILE_UNREADABLE;
                    const ef = addFileEntry(null, file.name, null, message);
                    if (!firstNew) firstNew = ef;
                } finally {
                    endWork();
                }
                renderNav();
                // 원본은 서버에 최근 8개만 남으므로, 고르기 전이라도 미리보기를 곧바로 받아 둔다.
                if (nf && nf.preview && nf.preview.state === "idle") {
                    startWork(prefix + file.name + "의 미리보기를 받는 중입니다");
                    try { await loadPreview(nf, PREVIEW_MAX, false); } finally { endWork(); }
                }
            }
            if (firstNew) select(firstNew, true);
            const bad = files.length - ok;
            setStatus((bad
                ? (ok ? "확인 완료 " + ok + "장, " : "") + "읽지 못한 파일 " + bad + "장. 읽지 못한 파일은 카드에서 까닭을 확인해 주세요."
                : "확인 완료 " + ok + "장. 아래 \"옮겨 적을 줄\"을 적어 주세요.") + (overLimit ? " " + PREVIEW_LIMIT_NOTE : ""), bad > 0);
        });
    }

    function openSample(kind) {
        enqueue(async function () {
            startWork("합성 예시 " + (kind === "case1" ? "CASE 1" : "CASE 2") + "를 만드는 중입니다");
            try {
                const v = await apiJson("/api/sample?kind=" + kind, { method: "POST" });
                const f = addFileEntry(v.id, or(get(v, ["report", "file", "name"]), kind), v.report, null);
                select(f, true);
                setStatus("합성 예시를 열었습니다. 실제 장비 파일이 아니므로 값을 옮겨 적지 마세요.");
            } catch (err) {
                setStatus(err.message, true);
            } finally {
                endWork();
            }
        });
    }

    async function loadExisting() {
        try {
            const list = await apiJson("/api/files");
            if (!Array.isArray(list) || !list.length) return;
            let failed = 0;
            list.forEach(function (item) {
                if (item.report) {
                    addFileEntry(item.id, or(get(item, ["report", "file", "name"]), "이름 없는 파일"), item.report, null,
                        { restore: true, dropped: item.in_memory === false });
                } else {
                    failed++;
                    addFileEntry(item.id, item.name || "이름 없는 파일", null, item.error || "까닭 모름");
                }
            });
            const firstReport = list.filter(function (item) { return item.report; })[0];
            if (!versionText && firstReport) setVersion(firstReport.report.version);
            select(state.files[0], false);
            const s = PG.preloadStatus(list.length, failed);
            setStatus(s.text, s.error);
        } catch (err) {
            setStatus(err.message, true);
        }
    }

    // ── 시작 ──
    let versionText = "";
    function setVersion(v) {
        if (!v) return;
        versionText = String(v);
        ui.version.textContent = "v" + versionText;
    }
    const metaVersion = versionMeta ? versionMeta.content : "";
    if (metaVersion && metaVersion.indexOf("__") !== 0) setVersion(metaVersion);
    else ui.version.textContent = "";

    ui.choose.addEventListener("click", function () { ui.files.click(); });
    ui.files.addEventListener("change", function () { addFiles(ui.files.files); });
    ui.sample1.addEventListener("click", function () { openSample("case1"); });
    ui.sample2.addEventListener("click", function () { openSample("case2"); });

    // 끌어 놓기: 창 어디에 놓아도 받는다(브라우저가 파일을 열어 화면이 바뀌지 않게 막는다).
    let dragDepth = 0;
    function hasFiles(e) {
        const types = e.dataTransfer ? e.dataTransfer.types : null;
        if (!types) return false;
        for (let i = 0; i < types.length; i++) if (types[i] === "Files") return true;
        return false;
    }
    window.addEventListener("dragenter", function (e) {
        if (!hasFiles(e)) return;
        e.preventDefault();
        dragDepth++;
        ui.drop.classList.add("dragging");
    });
    window.addEventListener("dragover", function (e) {
        if (!hasFiles(e)) return;
        e.preventDefault();
        e.dataTransfer.dropEffect = "copy";
    });
    window.addEventListener("dragleave", function () {
        dragDepth = Math.max(0, dragDepth - 1);
        if (!dragDepth) ui.drop.classList.remove("dragging");
    });
    window.addEventListener("drop", function (e) {
        if (!hasFiles(e)) return;
        e.preventDefault();
        dragDepth = 0;
        ui.drop.classList.remove("dragging");
        // 폴더를 끌어 놓으면 브라우저는 크기 0인 항목으로 준다. 알 수 있으면 미리 가려 둔다.
        const folders = [];
        const items = e.dataTransfer.items;
        const files = e.dataTransfer.files;
        if (items && items.length === files.length) {
            for (let i = 0; i < items.length; i++) {
                try {
                    const entry = items[i].webkitGetAsEntry ? items[i].webkitGetAsEntry() : null;
                    if (entry && entry.isDirectory) folders.push(files[i]);
                } catch (err) { /* 알 수 없으면 크기·형식으로 가린다 */ }
            }
        }
        addFiles(files, folders);
    });

    document.getElementById("copy-checklist").addEventListener("click", async function () {
        const ok = await copyText(checklistText(), document.getElementById("checklist-fallback"));
        setStatus(ok ? "점검표 답을 복사했습니다." : "클립보드를 쓸 수 없어 복사할 글을 상자에 띄웠습니다.", !ok);
    });
    document.getElementById("print").addEventListener("click", function () { window.print(); });

    ui.close.addEventListener("click", async function () {
        if (!window.confirm("프로그램을 종료할까요?\n옮겨 적기를 마쳤는지 먼저 확인해 주세요. 종료하면 이 화면은 더 쓸 수 없습니다.")) return;
        ui.close.disabled = true;
        try {
            await api("/api/close", { method: "POST" });
        } catch (err) {
            ui.close.disabled = false;
            setStatus("종료 요청을 보내지 못했습니다. exe의 검은 창을 직접 닫아 주세요. (" + err.message + ")", true);
            return;
        }
        const main = document.getElementById("main");
        for (let i = 0; i < main.children.length; i++) main.children[i].hidden = main.children[i] !== ui.closed;
        ui.closed.hidden = false;
        const foot = document.querySelector(".foot");
        if (foot) foot.hidden = true;
        document.title = "종료됨 · TIFF 장비 정보 확인";
        ui.close.textContent = "종료됨";
        state.closed = true;
    });

    // 점검표: 답이 바뀌면 남은 문항 수를 다시 세고 이 탭에 잠시 남긴다.
    const checklist = document.getElementById("checklist");
    function onChecklistChange() { persistChecklist(); updateTodo(); }
    checklist.addEventListener("input", onChecklistChange);
    checklist.addEventListener("change", onChecklistChange);

    // 답이 있는데 새로 고치거나 탭을 닫으려 하면 한 번 묻는다([프로그램 종료] 뒤에는 묻지 않는다).
    window.addEventListener("beforeunload", function (e) {
        if (state.closed || !hasAnswers()) return;
        e.preventDefault();
        e.returnValue = "";
    });

    // 인쇄할 때는 접어 둔 권장 줄도 펼친다.
    window.addEventListener("beforeprint", function () {
        const groups = document.querySelectorAll("details.tl-rec");
        for (let i = 0; i < groups.length; i++) groups[i].open = true;
    });

    restoreChecklist();
    updateChecklist();
    loadExisting();
    const bootNote = document.getElementById("boot-note");
    if (bootNote) bootNote.hidden = true;
    booted = true;
})();
