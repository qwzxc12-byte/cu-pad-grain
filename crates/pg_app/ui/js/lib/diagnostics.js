import { h } from "./dom.js";
import { dialog } from "./dialog.js";
import { errorText } from "./api.js";

const path = "/api/learning/diagnostics";

// The session owns the check, so switching between the two windows does not start another GPU worker.
export function mountDiagnostics(api, onBusy = () => {}) {
    const trigger = document.getElementById("ai-diagnostics");
    const summary = h("p", { role: "status", class: "ai-summary" });
    const list = h("dl", { class: "ai-checks" });
    const retry = h("button", { type: "button", class: "ui-btn", text: "다시 진단" });
    const content = h("div", {}, summary, list, retry);
    let pending = false;

    function show({ state, message, checks = [], optional_missing = [] }) {
        const ready = state === "ready";
        const busy = state === "checking";
        const noFinal = optional_missing.includes("0.4.33 최종 학습 모델");
        trigger.dataset.state = state;
        trigger.textContent = busy ? "AI 진단 중" : ready ? (noFinal ? "R3 사용 가능" : "AI 환경 정상") : "AI 환경 확인 필요";
        summary.textContent = message || (busy ? "이 PC의 Python과 GPU를 확인하고 있습니다. 창을 닫아도 진단은 계속됩니다."
            : ready ? "R3 가중치와 GPU를 확인했습니다. 분석을 시작할 때 선택한 가중치로 추론합니다."
            : "실패한 항목을 확인하고 다시 진단하세요. GPU 없이 분석하려면 ROI 확인에서 Canny를 선택하세요.");
        list.replaceChildren(...checks.flatMap(({ name, ok, detail }) => [
            h("dt", { class: ok ? "is-ok" : "is-error", text: name + (ok ? " 통과" : " 실패") }),
            h("dd", { text: detail })
        ]));
        for (const name of optional_missing) list.append(h("dt",{text:name}), h("dd",{text:"선택 모델이 설치되지 않았습니다."}));
        retry.disabled = busy;
        // 가중치 하나가 없어도 다른 모델과 Canny는 계속 쓸 수 있다.
        const failed=checks.filter(c=>!c.ok).map(c=>c.name);
        const unavailable=!ready&&!busy&&(!checks.length||failed.some(name=>["Python","전처리","필수 패키지","GPU 연산"].includes(name)));
        trigger.dataset.r3Failed = String(failed.includes("R3 가중치") || failed.includes("R3 추론과 병합"));
        trigger.dataset.finalFailed = String(noFinal || failed.includes("0.4.33 최종 학습 모델") || failed.includes("최종 모델 추론"));
        trigger.dataset.gpu=busy?"checking":unavailable?"unavailable":"ready";
        trigger.dispatchEvent(new Event("gpu-change"));
        onBusy(busy,unavailable);
    }

    async function check(refresh) {
        if (pending) return;
        pending = true;
        show({ state: "checking" });
        try {
            let result = await api.post(path, { refresh });
            while (result.state === "checking") {
                await new Promise(resolve => setTimeout(resolve, 1000));
                result = await api.get(path);
            }
            show(result);
        } catch (error) {
            show({ state: "error", message: errorText(error) });
        } finally {
            pending = false;
        }
    }

    trigger.addEventListener("click", () => {
        dialog.open({ title: "AI 실행 환경 진단", body: content });
        if (!pending) check(false);
    });
    retry.addEventListener("click", () => check(true));
    check(false);
}
