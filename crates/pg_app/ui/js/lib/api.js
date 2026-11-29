// 서버(127.0.0.1)와 주고받는 fetch 묶음.
//
// - 모든 요청에 세션 토큰 머리말(X-Session-Token)을 붙인다. 토큰은 index.html의
//   <meta name="session-token">에 서버가 심어 준다(확인 exe와 같은 방식, pg_httpd).
// - /api/ 아래 주소는 <img src>, <a href>로 부를 수 없다(토큰을 붙일 수 없어 403).
//   그림은 getBlob으로 받아 ObjectURL로 쓴다(CSP가 img-src blob:을 허용한다).
// - 오류는 언제나 ApiError { code, message, status }로 던진다. message는 한국어 문장이라 그대로 보여 주면 된다.
// - mode·credentials는 주지 않는다. 그래야 브라우저가 POST에 Origin을 붙인다(pg_httpd 문서 참고).

/** 서버 주소 모음(crates/pg_app/API.md 5절). */
export const PATHS = {
    session: "/api/view",
    quit: "/api/close"
};

/** 토큰 머리말 이름(pg_httpd::TOKEN_HEADER). */
export const TOKEN_HEADER = "X-Session-Token";

/** 서버가 꺼졌을 때 보여 줄 안내. */
export const OFFLINE_MESSAGE =
    "프로그램과 연결이 끊겼습니다. cu-pad-grain.exe가 켜져 있는지 확인하세요. 꺼졌다면 다시 실행하고 새로 열린 화면을 써 주세요. 올린 이미지와 결과는 프로그램을 끝내면 사라집니다.";

/** 서버에서 온 오류. */
export class ApiError extends Error {
    /**
     * @param {string} code 기계가 읽는 오류 종류. 서버가 준 code, 없으면 "http_<상태>", 연결이 끊기면 "offline"
     * @param {string} message 사람에게 보여 줄 한국어 문장
     * @param {number} [status] HTTP 상태(연결이 끊기면 0)
     * @param {any} [body] 서버가 보낸 JSON 본문(있으면)
     */
    constructor(code, message, status, body) {
        super(message);
        this.name = "ApiError";
        this.code = code;
        this.status = status || 0;
        this.body = body === undefined ? null : body;
    }
    get offline() {
        return this.code === "offline";
    }
}

/** index.html에 심긴 토큰. 서버가 바꿔 넣지 않았으면(자리 표시 "__...") 빈 문자열. */
export function readToken(doc) {
    const meta = (doc || document).querySelector('meta[name="session-token"]');
    const v = meta ? meta.content || "" : "";
    return v.startsWith("__") ? "" : v;
}

/** index.html에 심긴 프로그램 버전. 없으면 빈 문자열. */
export function readVersion(doc) {
    const meta = (doc || document).querySelector('meta[name="app-version"]');
    const v = meta ? meta.content || "" : "";
    return v.startsWith("__") ? "" : v;
}

const STATUS_TEXT = {
    400: "요청이 올바르지 않습니다.",
    403: "이 화면의 접속 정보가 맞지 않습니다. 프로그램이 새로 열어 준 창을 써 주세요.",
    404: "찾는 자료가 없습니다. 화면을 새로 고쳐 보세요.",
    408: "요청이 제시간에 끝나지 않았습니다. 다시 해 보세요.",
    409: "다른 작업과 겹쳤습니다. 화면을 새로 고친 뒤 다시 해 보세요.",
    413: "파일이 너무 큽니다.",
    500: "프로그램 안에서 오류가 났습니다. 같은 일이 계속되면 화면과 순서를 적어 알려 주세요.",
    503: "프로그램이 끝나는 중이거나 바쁩니다. 잠시 뒤 다시 해 보세요."
};

/**
 * API 묶음을 만든다.
 * @param {object} opts
 * @param {string} opts.token 세션 토큰
 * @param {string} [opts.base] 주소 앞에 붙일 것(기본 "")
 * @param {(err: ApiError) => void} [opts.onOffline] 연결이 끊겼을 때 한 번씩 부른다
 * @param {typeof fetch} [opts.fetchImpl] 시험용
 */
export function createApi(opts) {
    const token = opts.token || "";
    const base = opts.base || "";
    const fetchImpl = opts.fetchImpl || ((...a) => fetch(...a));
    const onOffline = typeof opts.onOffline === "function" ? opts.onOffline : null;

    async function send(path, init) {
        const req = Object.assign({}, init || {});
        req.headers = Object.assign({ [TOKEN_HEADER]: token }, req.headers || {});
        let res;
        try {
            res = await fetchImpl(base + path, req);
        } catch (e) {
            if (e && e.name === "AbortError") throw new ApiError("aborted", "요청을 취소했습니다.", 0);
            const err = new ApiError("offline", OFFLINE_MESSAGE, 0);
            if (onOffline) onOffline(err);
            throw err;
        }
        if (!res.ok) throw await toError(res);
        return res;
    }

    async function toError(res) {
        let body = null;
        try {
            body = await res.json();
        } catch (e) {
            body = null;
        }
        // 꼴 두 가지(API.md 1절): 앱 오류 {error:{code,message}}, 서버(pg_httpd) 거절 {error:"문장"}.
        const e = body && body.error;
        const obj = e && typeof e === "object" ? e : null;
        const msg = obj && typeof obj.message === "string" && obj.message ? obj.message
            : typeof e === "string" && e ? e
                : body && typeof body.message === "string" ? body.message
                    : STATUS_TEXT[res.status] || ("요청이 실패했습니다(HTTP " + res.status + ").");
        const code = obj && typeof obj.code === "string" ? obj.code
            : body && typeof body.code === "string" ? body.code : "http_" + res.status;
        return new ApiError(code, msg, res.status, body);
    }

    async function readJson(res) {
        if (res.status === 204) return null;
        const text = await res.text();
        if (!text) return null;
        try {
            return JSON.parse(text);
        } catch (e) {
            throw new ApiError("bad_json", "프로그램의 답을 읽지 못했습니다. 화면을 새로 고쳐 보세요.", res.status);
        }
    }

    return {
        mock: false,

        /** GET -> JSON */
        async get(path, init) {
            return readJson(await send(path, Object.assign({ method: "GET" }, init)));
        },

        /** POST(JSON 본문) -> JSON. body가 undefined면 빈 본문을 보낸다. */
        async post(path, body, init) {
            const req = Object.assign({ method: "POST" }, init);
            req.headers = Object.assign({}, req.headers);
            if (body !== undefined) {
                req.headers["Content-Type"] = "application/json";
                req.body = JSON.stringify(body);
            } else {
                req.body = "";
            }
            return readJson(await send(path, req));
        },

        /**
         * 파일 올리기: 본문은 파일 바이트 그대로, 이름은 퍼센트 인코딩해 머리말로 보낸다.
         * @param {string} path
         * @param {Blob} blob 파일(File)이나 Blob
         * @param {object} [o]
         * @param {string} [o.name] 보낼 이름. 폴더에서 온 파일은 상대 경로("조건A/die1.tif"). 기본은 blob.name
         * @param {object} [o.headers] 더 보낼 머리말(서버 API.md에 적힌 것)
         * @param {AbortSignal} [o.signal]
         */
        async postBytes(path, blob, o) {
            const opt = o || {};
            const name = opt.name || (blob && blob.name) || "";
            const headers = Object.assign({ "Content-Type": "application/octet-stream" }, opt.headers || {});
            if (name) headers["X-File-Name"] = encodeURIComponent(name);
            return readJson(await send(path, { method: "POST", headers, body: blob, signal: opt.signal }));
        },

        /** GET -> Blob(그림, 보고서 파일 등) */
        async getBlob(path, init) {
            const res = await send(path, Object.assign({ method: "GET" }, init));
            return res.blob();
        },

        /**
         * 파일 내려받기: getBlob으로 받아 브라우저의 저장 동작으로 넘긴다.
         * @param {string} path
         * @param {string} filename 저장할 이름(브라우저가 바꿀 수 있다)
         */
        async download(path, filename) {
            const blob = await this.getBlob(path);
            saveBlob(blob, filename);
            return blob;
        },

        /** 원래 fetch 응답이 필요할 때(머리말을 읽어야 할 때 등). 오류는 ApiError로 던진다. */
        raw: send
    };
}

/** Blob을 파일로 저장하게 한다. */
export function saveBlob(blob, filename) {
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = filename || "download";
    a.rel = "noopener";
    document.body.appendChild(a);
    a.click();
    a.remove();
    // 저장 대화가 주소를 읽을 시간을 준 뒤 놓는다.
    setTimeout(() => URL.revokeObjectURL(url), 60000);
}

/** 어떤 오류든 사람에게 보일 한국어 문장으로. */
export function errorText(err) {
    if (!err) return "알 수 없는 오류입니다.";
    if (err instanceof ApiError) return err.message;
    if (typeof err === "string") return err;
    return "화면에서 처리하지 못했습니다. 같은 동작을 한 번 더 해 보세요. (원인: " + String(err.message || err) + ")";
}
