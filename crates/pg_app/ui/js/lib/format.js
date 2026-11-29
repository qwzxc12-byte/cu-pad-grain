// 일반 숫자·크기 표시와 한국어 문구 도우미(조사, 촬영 시각). 측정값(평균 절편, ECD, BIF, GPD, 신뢰구간)의 자릿수 규칙은
// 서버(pg_compare::format)가 정한다. 화면은 서버가 만든 표시 글자를 그대로 쓰고, 여기 함수는 파일 크기·장수 같은 일반 값에만 쓴다.

const intFmt = new Intl.NumberFormat("ko-KR", { maximumFractionDigits: 0 });

/** 1234567 -> "1,234,567" */
export function fmtInt(n) {
    return Number.isFinite(n) ? intFmt.format(Math.round(n)) : "—";
}

/** 바이트 -> "12.3 MB" */
export function fmtBytes(n) {
    if (!Number.isFinite(n) || n < 0) return "—";
    if (n < 1024) return n + " B";
    const u = ["KB", "MB", "GB"];
    let v = n / 1024;
    let i = 0;
    while (v >= 1024 && i < u.length - 1) { v /= 1024; i++; }
    return (v >= 100 ? v.toFixed(0) : v.toFixed(1)) + " " + u[i];
}

/** n장 */
export function fmtCount(n, unit) {
    return fmtInt(n) + (unit || "장");
}

// ── 조사 고르기 ──
// 이름 끝 글자의 받침으로 조사를 고른다: josa("조건 A 큰 grain", "과/와") -> "과".
// 따옴표·괄호·빈칸은 건너뛰고 본다. 한글은 받침, 숫자는 읽는 소리, 영어는 끝 글자로 어림한다.

const DIGIT_FINAL = { 0: "ㅇ", 1: "ㄹ", 2: "", 3: "ㅁ", 4: "", 5: "", 6: "ㄱ", 7: "ㄹ", 8: "ㄹ", 9: "" };
const LETTER_FINAL = { l: "ㄹ", m: "ㅁ", n: "ㄴ" }; // 영어 단어 끝(…l, …m, …n)
const CAPITAL_FINAL = { L: "ㄹ", M: "ㅁ", N: "ㄴ", R: "ㄹ" }; // 낱자 하나(엘, 엠, 엔, 알)

/** 끝 소리의 받침: "" = 받침 없음, "ㄹ" = ㄹ 받침, 그 밖의 글자 = 받침 있음. */
function finalSound(word) {
    const t = String(word || "").replace(/[\s'"’”)\]}>.,]+$/u, "");
    if (!t) return "";
    const ch = t[t.length - 1];
    const code = ch.charCodeAt(0);
    if (code >= 0xac00 && code <= 0xd7a3) {
        const jong = (code - 0xac00) % 28;
        return jong === 0 ? "" : jong === 8 ? "ㄹ" : "ㅂ";
    }
    if (ch >= "0" && ch <= "9") return DIGIT_FINAL[ch];
    if (/[A-Z]/.test(ch) && (t.length === 1 || !/[A-Za-z]/.test(t[t.length - 2]))) return CAPITAL_FINAL[ch] || "";
    return LETTER_FINAL[ch.toLowerCase()] || "";
}

/**
 * 받침에 맞는 조사. pair = "을/를" | "이/가" | "은/는" | "과/와" | "으로/로" (앞이 받침 있을 때).
 * '으로/로'는 ㄹ 받침 뒤에 '로'를 쓴다.
 */
export function josa(word, pair) {
    const [withF, without] = String(pair).split("/");
    const f = finalSound(word);
    if (!f) return without;
    if (withF === "으로" && f === "ㄹ") return without;
    return withF;
}

/** 이름 + 조사: withJosa("'조건 A'", "이/가") -> "'조건 A'가". */
export function withJosa(word, pair) {
    return String(word) + josa(word, pair);
}

/**
 * 장비 정보의 촬영 날짜·시각(FEI: "11/21/2026", "08:36:00 AM") -> "2026-11-21 08:36".
 * 읽지 못하면 원문을 그대로 돌려준다.
 */
export function fmtTaken(date, time) {
    const raw = [date, time].filter(Boolean).join(" ");
    const d = /^\s*(\d{1,2})\/(\d{1,2})\/(\d{4})\s*$/.exec(String(date || ""));
    const iso = /^\s*(\d{4})[-./](\d{1,2})[-./](\d{1,2})\s*$/.exec(String(date || ""));
    let y, mo, da;
    if (d) { mo = Number(d[1]); da = Number(d[2]); y = d[3]; }
    else if (iso) { y = iso[1]; mo = Number(iso[2]); da = Number(iso[3]); }
    else return raw;
    if (mo < 1 || mo > 12 || da < 1 || da > 31) return raw;
    let out = y + "-" + String(mo).padStart(2, "0") + "-" + String(da).padStart(2, "0");
    const t = /^\s*(\d{1,2}):(\d{2})(?::\d{2}(?:\.\d+)?)?\s*([AaPp][Mm])?\s*$/.exec(String(time || ""));
    if (t) {
        let hh = Number(t[1]);
        const ap = t[3] ? t[3].toUpperCase() : "";
        if (ap === "PM" && hh < 12) hh += 12;
        if (ap === "AM" && hh === 12) hh = 0;
        if (hh <= 23) out += " " + String(hh).padStart(2, "0") + ":" + t[2];
    } else if (time) {
        return raw;
    }
    return out;
}

/**
 * 화면 용어를 '픽셀 크기'(계획서 용어) 하나로 맞춘다. 서버 문장에 '화소 크기'가 섞여 와도 같은 말로 보인다.
 * (글자만 바꾼다. 값·단위는 그대로.)
 */
export function pxTerm(s) {
    return typeof s === "string" ? s.replace(/화소\s*크기/g, "픽셀 크기") : s;
}

/** 설정 설명 앞의 영어 이름("weak boundary support: …")을 뗀다. 키 이름은 따로 괄호로 보인다. */
export function cleanSettingDesc(desc) {
    return String(desc || "").replace(/^\s*[A-Za-z][A-Za-z0-9 _\-]{0,40}:\s*/, "");
}
