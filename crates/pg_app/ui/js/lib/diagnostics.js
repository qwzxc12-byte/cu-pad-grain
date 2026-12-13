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

    function show({ state, message, checks = [] }) {
        const ready = state === "ready";
        const busy = state === "checking";
        trigger.dataset.state = state;
        trigger.textContent = busy ? "AI 진단 중" : ready ? "R3 환경 정상" : "AI 환경 확인 필요";
        summary.textContent = message || (busy ? "이 PC의 Python과 GPU를 확인하고 있습니다. 창을 닫아도 진단은 계속됩니다."
            : ready ? "R3 분석에 필요한 환경을 확인했습니다. 실제 모델 추론은 분석할 때 실행됩니다."
            : "실패한 항목을 확인하고 다시 진단하세요. 기본 Canny 분석은 계속 사용할 수 있습니다.");
        list.replaceChildren(...checks.flatMap(({ name, ok, detail }) => [
            h("dt", { class: ok ? "is-ok" : "is-error", text: name + (ok ? " 통과" : " 실패") }),
            h("dd", { text: detail })
        ]));
        retry.disabled = busy;
        onBusy(busy);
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
