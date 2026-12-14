// 움직임 도우미: 고른 칸 뒤로 미끄러지는 알약(단계 표시, 나눠 고르기).
//
// 움직임의 시간·가속은 base.css의 --dur-*, --ease-* 변수를 쓴다. '동작 줄이기'를 켠 PC에서는 base.css가
// 움직임을 없애고 자리만 바꾼다. 고른 것은 알약 말고 글자 굵기·aria 상태로도 알 수 있다.

import { h } from "./dom.js";

/**
 * 칸 묶음(track) 안에 알약을 둔다. track은 position: relative여야 한다.
 * @param {HTMLElement} track
 * @param {() => (HTMLElement|null)} target 지금 고른 칸(없으면 알약을 숨긴다)
 * @returns {{el: HTMLElement, sync: () => void}} sync: 고른 칸이 바뀌었을 때 부른다
 */
export function slidingPill(track, target) {
    const el = h("span", { class: "ui-pill", "aria-hidden": "true", hidden: true });
    track.prepend(el);
    let placed = false;
    function sync(animate = true) {
        const t = target();
        const w = t ? t.offsetWidth : 0;
        if (!t || !w) {
            el.hidden = true;
            placed = false;
            return;
        }
        // 처음 표시하거나 폭이 줄었을 때 이전 위치가 화면 밖으로 튀어나오지 않게 한다.
        const instant = !placed || !animate;
        if (instant) el.classList.add("is-still");
        el.hidden = false;
        const a = track.getBoundingClientRect();
        const b = t.getBoundingClientRect();
        el.style.transform = "translate(" + (b.left - a.left) + "px, " + (b.top - a.top) + "px)";
        el.style.width = w + "px";
        el.style.height = t.offsetHeight + "px";
        if (instant) {
            placed = true;
            void el.offsetWidth;
            el.classList.remove("is-still");
        }
    }
    // 창 크기·글꼴·보임 여부가 바뀌면 자리를 다시 잡는다(화면에 붙기 전에는 크기가 0이다).
    if (typeof ResizeObserver === "function") new ResizeObserver(() => sync(false)).observe(track);
    return { el, sync };
}
