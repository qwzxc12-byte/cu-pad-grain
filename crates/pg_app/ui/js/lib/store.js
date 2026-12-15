// 세션 보기(서버가 주는 JSON)를 들고 있다가, 바뀌면 구독자에게 알린다.
//
// - 서버가 일하는 중(progress.running: void 찾기·분석)이면 1초마다, 아니면 요청이 있을 때(refresh)만 다시 읽는다.
// - 서버 응답의 "꼴"에 기대는 곳은 이 파일의 normalize() 하나뿐이다(main.js가 쓰는 단계·진행 정보).
//   꼴의 기준은 crates/pg_app/API.md다. 화면 모듈은 store.get()으로 원래 보기를 그대로 읽는다.

import { PATHS, ApiError } from "./api.js";

/** 화면 단계 순서와 이름표. 위쪽 단계 표시가 쓴다. */
export const STEPS = [
    { id: "input", no: 1, label: "입력", short: "입력" },
    { id: "roi", no: 2, label: "ROI 확인", short: "ROI" },
    { id: "results", no: 3, label: "결과", short: "결과" },
    { id: "report", no: 4, label: "보고서", short: "보고서" }
];

const STEP_IDS = STEPS.map((x) => x.id);

/** 서버 stage -> 화면 이름(API.md 1절). 보고서 화면은 서버 단계 results에서 함께 열린다. */
const SERVER_STAGES = {
    collect: "input",
    roi: "roi",
    results: "results"
};

/**
 * 서버 보기 -> main.js가 쓰는 꼴.
 * 결과: { stage, serverStage, steps: [{id,no,label,short,state,reason,hint}], jobs: {running,done,total,text}, version, imageCount }
 * state: done(끝남) | current(진행 중인 단계. 지금 보는 화면과 다를 수 있다) | available(갈 수 있음) | locked(아직 못 감)
 */
export function normalize(raw) {
    const v = raw && typeof raw === "object" ? raw : {};
    const serverStage = SERVER_STAGES[v.stage] ? v.stage : null;
    const stage = serverStage ? SERVER_STAGES[serverStage] : "input";
    const curIndex = STEP_IDS.indexOf(stage);
    const steps = STEPS.map((def, i) => {
        let state = i < curIndex ? "done" : i === curIndex ? "current" : "locked";
        if (def.id === "report" && serverStage === "results" && v.results_ready && v.next?.can !== false) state = "available";
        // 분석이 끝났으면 결과 단계는 끝난 것이다(지금 보는 화면인지는 steps.update의 viewing이 정한다).
        if (def.id === "results" && serverStage === "results" && v.results_ready === true) state = "done";
        let reason = "";
        let hint = "";
        if (state === "locked") ({ reason, hint } = lockReason(def.id, serverStage, v.next));
        return Object.assign({}, def, { state, reason, hint: hint || reason });
    });

    const j = v.progress && typeof v.progress === "object" ? v.progress : {};
    const total = toCount(j.total);
    const done = Math.min(toCount(j.done), total);
    const running = !!j.running;
    const msg = typeof j.message === "string" ? j.message : "";
    const text = running ? msg || (total ? total + "장 중 " + done + "장 끝" : "처리 중") : "";
    return {
        stage,
        serverStage: serverStage || "",
        steps,
        jobs: { running, done, total, text },
        version: typeof v.program_version === "string" ? v.program_version : "",
        imageCount: toCount(v.image_count)
    };
}

/** 잠긴 단계의 이유: reason = 누르면 보일 설명(무엇을 하면 열리는지), hint = 단계 표시 안의 짧은 글. */
function lockReason(id, serverStage, next) {
    const reasons = next && Array.isArray(next.reasons) ? next.reasons.filter((x) => typeof x === "string" && x) : [];
    if (id === "roi") {
        return { reason: "1 입력에서 [다음]을 누르면 열립니다." + (reasons.length ? " " + reasons.join(" ") : ""), hint: "[다음]으로 열림" };
    }
    if (id === "results" || id === "report") {
        if (id === "report" && serverStage === "results") {
            return { reason:reasons.join(" ") || "분석 완료 후 보고서를 열 수 있습니다.", hint:"결과 확인 필요" };
        }
        return serverStage === "roi"
            ? { reason: "2 ROI 확인에서 [분석 시작]을 누르면 열립니다.", hint: "[분석 시작]으로 열림" }
            : { reason: "이미지를 넣고 2 ROI 확인에서 [분석 시작]을 누르면 열립니다.", hint: "분석 뒤 열림" };
    }
    return { reason: "", hint: "" };
}

function toCount(x) {
    const n = Number(x);
    return Number.isFinite(n) && n > 0 ? Math.floor(n) : 0;
}

/**
 * 저장소를 만든다.
 * @param {object} api createApi()의 결과
 * @param {object} [opts]
 * @param {string} [opts.path] 세션 보기 주소(기본 PATHS.session)
 * @param {number} [opts.pollMs] 일하는 중 다시 읽는 간격(기본 1000)
 */
export function createStore(api, opts) {
    const o = Object.assign({ path: PATHS.session, pollMs: 1000 }, opts);
    let raw = null;
    let nav = normalize(null);
    let status = "idle"; // idle | loading | ok | offline | error
    let lastError = null;
    let timer = null;
    let inflight = null;
    let stopped = false;
    const subs = new Set();
    const statusSubs = new Set();

    function setStatus(next, err) {
        lastError = err || null;
        if (status === next && !err) return;
        status = next;
        for (const fn of Array.from(statusSubs)) safeCall(fn, status, lastError);
    }

    function publish() {
        for (const fn of Array.from(subs)) safeCall(fn, raw, nav);
    }

    function schedule() {
        if (timer) clearTimeout(timer);
        timer = null;
        if (stopped) return;
        // 일하는 중이면 1초마다. 연결이 끊겼으면 3초마다 다시 붙어 본다.
        if (nav.jobs.running) timer = setTimeout(() => refresh().catch(() => {}), o.pollMs);
        else if (status === "offline") timer = setTimeout(() => refresh().catch(() => {}), 3000);
    }

    /** 서버에서 다시 읽는다. 같은 때 여러 번 불러도 요청은 하나만 나간다. */
    function refresh() {
        if (inflight) return inflight;
        if (status !== "ok") setStatus(raw ? status : "loading");
        inflight = (async () => {
            try {
                const v = await api.get(o.path);
                set(v);
                setStatus("ok");
                return raw;
            } catch (err) {
                setStatus(err instanceof ApiError && err.offline ? "offline" : "error", err);
                throw err;
            } finally {
                inflight = null;
                schedule();
            }
        })();
        return inflight;
    }

    /** POST 응답 등으로 새 보기를 받았을 때 직접 넣는다. 이미 받은 것보다 옛 보기(seq가 작음)면 버린다. */
    function set(v) {
        if (v && raw && Number.isFinite(v.seq) && Number.isFinite(raw.seq) && v.seq < raw.seq) {
            schedule();
            return;
        }
        raw = v && typeof v === "object" ? v : {};
        nav = normalize(raw);
        publish();
        schedule();
    }

    return {
        /** 지금 들고 있는 서버 보기(아직 못 읽었으면 null). 고치지 말고 읽기만 한다. */
        get: () => raw,
        /** main.js용 요약(normalize 결과). */
        nav: () => nav,
        /** "idle" | "loading" | "ok" | "offline" | "error" */
        status: () => status,
        lastError: () => lastError,
        refresh,
        set,
        /** 보기가 바뀔 때마다 fn(raw, nav). 떼는 함수를 돌려준다. */
        subscribe(fn) {
            subs.add(fn);
            return () => subs.delete(fn);
        },
        /** 연결 상태가 바뀔 때마다 fn(status, error). */
        onStatus(fn) {
            statusSubs.add(fn);
            return () => statusSubs.delete(fn);
        },
        stop() {
            stopped = true;
            if (timer) clearTimeout(timer);
            timer = null;
        }
    };
}

function safeCall(fn, a, b) {
    try {
        fn(a, b);
    } catch (e) {
        console.error("구독 함수 오류", e);
    }
}
