// 단계 표시: 1 입력 -> 2 ROI 확인 -> 3 결과 -> 4 보고서.
// 끝난 단계(✓), 지금 보는 화면(●. 보는 화면은 하나뿐이다), 갈 수 있는 단계, 아직 갈 수 없는 단계(자물쇠 + 이유)를 글자와 아이콘으로 함께 보인다.
//
// const s = stepIndicator({ onSelect(id) {} });  s.update(nav.steps, "roi");

import { h, clear, uid } from "./dom.js";
import { icon } from "./icons.js";
import { slidingPill } from "./motion.js";

const STATE_TEXT = { done: "끝남", current: "진행 중인 단계", available: "갈 수 있음", locked: "아직 갈 수 없음" };

/**
 * @param {object} o
 * @param {(id: string) => void} o.onSelect 단계를 눌렀을 때(갈 수 없는 단계면 부르지 않고 이유를 보인다)
 * @param {(id: string) => void} [o.onBack] [‹ 이전]을 눌렀을 때(없으면 onSelect)
 */
export function stepIndicator(o) {
    const list = h("ol", { class: "ui-steps-list" });
    const track = h("div", { class: "ui-steps-track" }, list);
    let viewingBtn = null;
    let sig = "";
    const pill = slidingPill(track, () => viewingBtn);
    const why = h("p", { class: "ui-steps-why", role: "status", "aria-live": "polite", hidden: true });
    // 왼쪽의 [‹ 이전 단계] 단추: 어느 화면에서든 같은 자리에서 한 단계 앞으로 돌아간다(setBack으로 정한다).
    const backLabel = h("span");
    const back = h("button", { type: "button", class: "ui-steps-back", hidden: true }, icon("chevronLeft"), backLabel);
    let backTarget = null;
    back.addEventListener("click", () => { if (backTarget) (o.onBack || o.onSelect)(backTarget.id); });
    const el = h("nav", { class: "ui-steps", "aria-label": "분석 단계" }, back, track, why);

    /** 이전 단계 단추를 정한다. t = { id, label, title } 또는 null(숨김). */
    function setBack(t) {
        backTarget = t || null;
        back.hidden = !backTarget;
        backLabel.textContent = backTarget ? backTarget.label : "";
        back.title = backTarget ? backTarget.title || backTarget.label + "(으)로 돌아갑니다" : "";
        back.setAttribute("aria-label", backTarget ? "이전: " + backTarget.label : "이전");
    }
    let hideTimer = null;

    function showWhy(step) {
        why.textContent = step.no + " " + step.label + ": " + (step.reason || "아직 갈 수 없습니다.");
        why.hidden = false;
        if (hideTimer) clearTimeout(hideTimer);
        hideTimer = setTimeout(() => { why.hidden = true; }, 8000);
    }

    function update(steps, viewing) {
        // 진행 중에는 1초마다 불린다. 바뀐 것이 없으면 그대로 둔다(단추의 초점이 사라지지 않게).
        const next = JSON.stringify([viewing, steps.map((st) => [st.id, st.state, st.reason, st.hint])]);
        if (next === sig) return;
        sig = next;
        const focused = document.activeElement && list.contains(document.activeElement) ? document.activeElement.dataset.step : null;
        clear(list);
        viewingBtn = null;
        for (const st of steps) {
            const isViewing = st.id === viewing;
            const stateText = isViewing ? "현재 화면" : st.state === "locked" ? st.reason : STATE_TEXT[st.state] || "";
            const reasonId = st.state === "locked" && st.reason ? uid("step-why") : null;
            const b = h("button", {
                type: "button",
                class: ["ui-step", st.state === "current" ? "is-reached" : "is-" + st.state, isViewing && "is-viewing"],
                "aria-current": isViewing ? "step" : null,
                "aria-label": st.no + "단계 " + st.label + (isViewing ? ", 현재 화면" : st.state === "locked" ? ", 아직 갈 수 없음" : st.state === "done" ? ", 끝남" : ""),
                "aria-disabled": st.state === "locked" ? "true" : null,
                "aria-describedby": reasonId,
                title: stateText,
                dataset: { step: st.id }
            },
                h("span", { class: "ui-step-no", "aria-hidden": "true" },
                    st.state === "done" && !isViewing ? icon("check") : st.state === "locked" ? icon("lock") : h("span", { text: String(st.no) })),
                h("span", { class: "ui-step-text" },
                    h("span", { class: "ui-step-label" }, h("span", { class: "u-sr-only", text: st.no + "단계 " }), h("span", { class: "ui-step-full", text: st.label }), h("span", { class: "ui-step-short", "aria-hidden": "true", text: st.short || st.label })),
                    // 단계 칸 안에는 짧은 글(hint)을 보이고, 전체 이유는 title·누르면 나오는 줄·화면 낭독기(sr-only)로 준다.
                    h("span", { class: "ui-step-state", "aria-hidden": st.state === "locked" ? "true" : null, text: st.state === "locked" && st.reason ? (st.hint || st.reason) : stateText }),
                    reasonId ? h("span", { class: "u-sr-only", id: reasonId, text: st.reason }) : null
                )
            );
            b.addEventListener("click", () => {
                if (st.state === "locked") showWhy(st);
                else o.onSelect(st.id);
            });
            list.appendChild(h("li", { class: "ui-steps-item" }, b));
            if (isViewing) viewingBtn = b;
            if (focused === st.id) b.focus({ preventScroll: true });
        }
        pill.sync();
    }

    return { el, update, setBack };
}
