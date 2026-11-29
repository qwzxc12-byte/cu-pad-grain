"use strict";
// 화면이 서버에 여러 요청을 보내 보고 결과를 목록으로 보여 준다.
const token = document.querySelector('meta[name="session-token"]').content;
const results = document.querySelector("#results");
const summary = document.querySelector("#summary");
const quitButton = document.querySelector("#quit");
const MIB = 1024 * 1024;
let passed = 0;
let failed = 0;

function report(name, ok, detail) {
    const item = document.createElement("li");
    item.className = ok ? "pass" : "fail";
    item.textContent = (ok ? "통과" : "실패") + " · " + name + (detail ? " — " + detail : "");
    results.append(item);
    if (ok) passed += 1; else failed += 1;
}

function expect(condition, message) {
    if (!condition) throw new Error(message);
}

async function check(name, run) {
    try {
        report(name, true, (await run()) || "");
    } catch (error) {
        report(name, false, String((error && error.message) || error));
    }
}

function withToken(extra) {
    return Object.assign({"X-Session-Token": token}, extra || {});
}

async function runAll() {
    await check("스타일 파일이 적용된다 (CSP style-src 'self')", async () => {
        const style = getComputedStyle(document.querySelector("h1")).borderBottomStyle;
        expect(style === "solid", "h1 아래 테두리: " + style);
    });

    await check("인라인 스크립트는 CSP가 막는다", async () => {
        expect(document.documentElement.dataset.inline === undefined, "인라인 스크립트가 실행되었습니다");
    });

    await check("응답에 보안 머리말이 붙는다", async () => {
        const res = await fetch("/");
        expect(res.status === 200, "상태 " + res.status);
        const wanted = {
            "cache-control": "no-store",
            "x-content-type-options": "nosniff",
            "referrer-policy": "no-referrer",
            "x-frame-options": "DENY",
            "cross-origin-resource-policy": "same-origin",
            "cross-origin-opener-policy": "same-origin",
        };
        for (const [name, value] of Object.entries(wanted)) {
            expect(res.headers.get(name) === value, name + ": " + res.headers.get(name));
        }
        const csp = res.headers.get("content-security-policy") || "";
        expect(csp.startsWith("default-src 'none'; script-src 'self'; style-src 'self';"), "CSP: " + csp);
    });

    await check("토큰을 붙인 POST가 된다 (브라우저가 Origin을 붙인다)", async () => {
        const body = "한글 본문 " + "x".repeat(1000);
        const res = await fetch("/api/echo", {method: "POST", headers: withToken(), body});
        expect(res.status === 200, "상태 " + res.status);
        const info = await res.json();
        expect(info.bytes === new TextEncoder().encode(body).length, "받은 크기 " + info.bytes);
        expect(info.origin === location.origin, "Origin: " + info.origin);
        expect(info.host === location.host, "Host: " + info.host);
        return "Origin " + info.origin + ", Host " + info.host;
    });

    await check("토큰 없는 /api/ 요청은 403과 한국어 설명을 받는다", async () => {
        const res = await fetch("/api/echo", {method: "POST", body: "x"});
        expect(res.status === 403, "상태 " + res.status);
        const info = await res.json();
        expect(info.error.includes("세션 토큰"), info.error);
        return info.error;
    });

    await check("틀린 토큰은 403", async () => {
        const wrong = token.slice(0, -1) + (token.endsWith("0") ? "1" : "0");
        const res = await fetch("/api/echo", {method: "POST", headers: {"X-Session-Token": wrong}, body: "x"});
        expect(res.status === 403, "상태 " + res.status);
    });

    await check("한글 질의가 풀린다", async () => {
        const params = new URLSearchParams({"이름": "구리 패드", "조건": "A+B&C=D"});
        const res = await fetch("/api/echo?" + params, {method: "POST", headers: withToken(), body: ""});
        expect(res.status === 200, "상태 " + res.status);
        const info = await res.json();
        expect(info.query["이름"] === "구리 패드", "이름: " + info.query["이름"]);
        expect(info.query["조건"] === "A+B&C=D", "조건: " + info.query["조건"]);
    });

    await check("한글과 공백이 든 경로가 풀린다", async () => {
        const res = await fetch("/시료/Cu 패드.tif");
        expect(res.status === 200, "상태 " + res.status);
        const text = await res.text();
        expect(text === "/시료/Cu 패드.tif", "받은 경로: " + text);
    });

    await check("8 MiB 올리기", async () => {
        const size = 8 * MIB;
        const data = new Uint8Array(size);
        let sum = 0;
        for (let i = 0; i < size; i += 1) {
            data[i] = (i * 31 + 7) & 255;
            sum += data[i];
        }
        const started = performance.now();
        const res = await fetch("/api/echo", {
            method: "POST",
            headers: withToken({"Content-Type": "application/octet-stream"}),
            body: data,
        });
        expect(res.status === 200, "상태 " + res.status);
        const info = await res.json();
        expect(info.bytes === size, "받은 크기 " + info.bytes);
        expect(info.sum === sum, "합이 다릅니다");
        return Math.round(performance.now() - started) + " ms";
    });

    await check("한도(16 MiB)를 넘는 올리기는 413과 한국어 설명을 받는다", async () => {
        const res = await fetch("/api/echo", {method: "POST", headers: withToken(), body: new Uint8Array(17 * MIB)});
        expect(res.status === 413, "상태 " + res.status);
        const info = await res.json();
        expect(info.error.includes("16 MiB"), info.error);
        return info.error;
    });

    await check("HEAD는 본문 없이 길이만 온다", async () => {
        const res = await fetch("/", {method: "HEAD"});
        expect(res.status === 200, "상태 " + res.status);
        expect((await res.text()) === "", "본문이 왔습니다");
        expect(Number(res.headers.get("content-length")) > 0, "Content-Length: " + res.headers.get("content-length"));
    });

    await check("PUT은 405", async () => {
        const res = await fetch("/api/echo", {method: "PUT", headers: withToken(), body: "x"});
        expect(res.status === 405, "상태 " + res.status);
        expect(res.headers.get("allow") === "GET, HEAD, POST", "Allow: " + res.headers.get("allow"));
    });

    await check("없는 주소는 404와 JSON 오류", async () => {
        const res = await fetch("/no-such-page");
        expect(res.status === 404, "상태 " + res.status);
        const info = await res.json();
        expect(typeof info.error === "string" && info.error.length > 0, "error 없음");
    });

    await check("핸들러 panic은 500이고 그 뒤에도 서버가 돈다", async () => {
        const res = await fetch("/panic");
        expect(res.status === 500, "상태 " + res.status);
        const again = await fetch("/");
        expect(again.status === 200, "다음 요청 상태 " + again.status);
    });

    await check("요청 12개를 한꺼번에 보내도 모두 답이 온다", async () => {
        const jobs = [];
        for (let i = 0; i < 12; i += 1) {
            jobs.push(fetch("/api/echo?i=" + i, {method: "POST", headers: withToken(), body: "n" + i})
                .then(res => res.json())
                .then(info => info.query.i === String(i) && info.bytes === ("n" + i).length));
        }
        const all = await Promise.all(jobs);
        expect(all.every(Boolean), "일부 응답이 맞지 않습니다");
    });

    summary.textContent = "확인 끝: 통과 " + passed + " · 실패 " + failed;
    summary.className = failed ? "fail" : "pass";
    document.title = (failed ? "실패 " + failed : "모두 통과") + " · pg_httpd 브라우저 확인";
}

// "다른 사이트" 역할. 주소에 ?victim=<포트>를 붙여 열면, 그 포트에서 돌고 있는 확인 서버(지키는 쪽)를
// 다른 사이트인 척 불러 본다. 여기서 '통과'는 "이 화면이 그 서버의 응답을 읽지 못했다"는 뜻이다.
// 서버가 실제로 거절했는지는 지키는 쪽 콘솔의 [거절] 줄로 확인한다.
async function runAsOtherSite(victimPort) {
    const victim = "http://127.0.0.1:" + victimPort;
    document.querySelector("h1").textContent = "다른 사이트 역할: 포트 " + victimPort + " 서버를 불러 보기";

    const own = await fetch("/");
    const csp = own.headers.get("content-security-policy") || "";
    if (csp.startsWith("default-src 'none'")) {
        report("준비", false,
            "이 화면의 서버를 --csp \"default-src * 'unsafe-inline' data: blob:\" 로 띄워야 다른 서버를 부를 수 있습니다");
        summary.textContent = "확인하지 못했습니다.";
        summary.className = "fail";
        return;
    }

    // run은 {blocked, detail}을 돌려주거나, 브라우저가 막으면 예외를 던진다.
    const blocked = (name, run) => check(name, async () => {
        let outcome;
        try {
            outcome = await run();
        } catch (error) {
            return "막힘 (" + error.name + ")";
        }
        expect(outcome.blocked, outcome.detail);
        return outcome.detail;
    });
    const loads = (make) => new Promise((resolve) => {
        const element = make();
        element.onload = () => resolve({blocked: false, detail: "다른 서버의 파일이 로드되었습니다"});
        element.onerror = () => resolve({blocked: true, detail: "막힘 (로드 실패)"});
    });

    await blocked("토큰 머리말을 붙인 POST (브라우저가 먼저 묻는 요청에서 막힌다)", async () => {
        const res = await fetch(victim + "/api/echo", {method: "POST", headers: {"X-Session-Token": "0".repeat(32)}, body: "x"});
        return {blocked: false, detail: "응답을 받았습니다: 상태 " + res.status};
    });
    await blocked("머리말 없는 POST /api/quit (no-cors)", async () => {
        const res = await fetch(victim + "/api/quit", {method: "POST", mode: "no-cors", body: "x"});
        return {blocked: res.type === "opaque", detail: "응답 종류 " + res.type + " (내용을 읽을 수 없음)"};
    });
    await blocked("GET / 로 화면(세션 토큰이 든 HTML) 읽기", async () => {
        const res = await fetch(victim + "/");
        return {blocked: false, detail: "응답을 받았습니다: 상태 " + res.status};
    });
    await blocked("GET / (no-cors)", async () => {
        const res = await fetch(victim + "/", {mode: "no-cors"});
        return {blocked: res.type === "opaque", detail: "응답 종류 " + res.type + " (내용을 읽을 수 없음)"};
    });
    await check("sendBeacon으로 POST /api/quit 보내기 (결과는 지키는 쪽 콘솔에서 확인)", async () => {
        navigator.sendBeacon(victim + "/api/quit", "x");
        return "보냈습니다";
    });
    await blocked("<img src>로 GET /api/echo", () => loads(() => {
        const image = new Image();
        image.src = victim + "/api/echo";
        return image;
    }));
    await blocked("<script src>로 GET /check.js", () => loads(() => {
        const script = document.createElement("script");
        script.src = victim + "/check.js?as-other-site";
        document.head.append(script);
        return script;
    }));
    await blocked("WebSocket으로 /api/echo 연결", () => new Promise((resolve) => {
        const socket = new WebSocket("ws://127.0.0.1:" + victimPort + "/api/echo");
        socket.onopen = () => resolve({blocked: false, detail: "연결되었습니다"});
        socket.onerror = () => resolve({blocked: true, detail: "막힘 (연결 실패)"});
        setTimeout(() => resolve({blocked: false, detail: "5초 안에 결과가 없습니다"}), 5000);
    }));

    summary.textContent = "다른 사이트 역할 확인 끝: 통과 " + passed + " · 실패 " + failed
        + ". 이제 포트 " + victimPort + " 서버의 콘솔에 [거절] 줄이 찍혔는지, 그 서버가 계속 돌고 있는지 확인해 주세요.";
    summary.className = failed ? "fail" : "pass";
    document.title = (failed ? "실패 " + failed : "모두 막힘") + " · 다른 사이트 역할";
}

quitButton.addEventListener("click", async () => {
    quitButton.disabled = true;
    try {
        const res = await fetch("/api/quit", {method: "POST", headers: withToken()});
        if (!res.ok) throw new Error("상태 " + res.status);
        summary.textContent = "확인 서버를 종료했습니다. 이 탭을 닫아 주세요.";
    } catch (error) {
        quitButton.disabled = false;
        summary.textContent = "종료 요청이 실패했습니다: " + error;
    }
});

const victimPort = new URLSearchParams(location.search).get("victim");
if (victimPort !== null && /^[0-9]{1,5}$/.test(victimPort)) {
    runAsOtherSite(victimPort);
} else {
    runAll();
}
