import { h, clear } from "../../lib/dom.js";
import { createImageCache } from "../shared/images.js";

const processSteps = (method, contrast) => [
    ["입력 영상", ["base"]],
    ["대비 보정 · " + contrast, ["contrast"]],
    ["경계 후보 · " + method, ["edges"]],
    ["거리 지도와 씨앗 (빨간 점)", ["seeds"]],
    ["Watershed 영역 (색은 영역 구분)", ["watershed"]],
    ["측정에 사용한 결정립 경계", ["base", "boundaries"]]
];

export function resultFigures(ctx, im, result, version) {
    const { api, ui } = ctx;
    let active = true, stale = false;
    const cache = createImageCache(api, { version, onStale() {
        if (stale || !active) return;
        stale = true;
        status.hidden = false;
        status.replaceChildren("분석 결과가 바뀌었습니다. ",
            ui.button("현재 결과 확인", () => ctx.store.refresh().catch(e => ui.toast.error(e))));
    } });
    const get = (kind) => cache.get(kind, im.ref, kind, 1600);
    const rawHost = h("div");
    const overlayHost = h("div");
    const options = { height: "short", sourceWidth: im.width, sourceHeight: im.height };
    // 원본 영상 좌표의 중심과 배율을 연결한다. 반대쪽에서 적용한 변경은 다시 보내지 않는다.
    const link=h("input",{type:"checkbox",checked:true});
    const applied=new WeakMap();
    let paired=false;
    function mirror(from,to,v){
        if(!paired || !active || !link.checked)return;
        const last=applied.get(from);
        if(last&&last.z===v.z&&last.tx===v.tx&&last.ty===v.ty)return;
        applied.set(from,v);
        to.zoomTo(v.z,(from.viewport.clientWidth/2-v.tx)/v.z,(from.viewport.clientHeight/2-v.ty)/v.z);
        applied.set(to,to.getView());
    }
    const roi = im.shape || {};
    const fitPoints = roi.roi?.map(([x, y]) => ({ x, y }));
    const raw = ui.createViewer(rawHost, { ...options, fitPoints, baseOnly:true, onViewChange:v=>mirror(raw,overlay,v), label: im.file_name + " 분석 입력", legend: false });
    const overlay = ui.createViewer(overlayHost, { ...options, onViewChange:v=>mirror(overlay,raw,v), label: im.file_name + " 분석 결과", legend: true });
    const caption = roi.roi_edited ? "분석 결과 · 수정한 ROI" : "분석 결과 · 자동 ROI";
    const status = h("p", { role: "status", class: "ui-muted", text: "그림을 불러오는 중입니다…" });
    link.addEventListener("change",()=>{ applied.delete(raw); mirror(raw,overlay,raw.getView()); });
    const el = h("div", { class: "res-figures" },
        h("label",{class:"res-sync"},link," 원본과 분석 결과 확대·이동 함께하기"),
        h("div", { class: "res-pair" },
            h("figure", {}, h("figcaption", { text: "분석 입력 · 경계 표시 없음" }), rawHost),
            h("figure", {}, h("figcaption", { text: caption }), overlayHost)), status);

    async function compare() {
        try {
            const base = await get("base");
            if (!active) return;
            if (!base) throw new Error("원본을 읽지 못했습니다.");
            await Promise.all([raw.setBase(base), overlay.setBase(base)]);
            if (!active) return;
            const layers = [["boundaries", "결정립 경계", "boundary"]];
            if (result.bond?.voids?.length) layers.push(["voids", "void", "other"]);
            for (const [kind, label, type] of layers) {
                const url = await get(kind);
                if (!active) return;
                if (!url) throw new Error(label + " 그림을 읽지 못했습니다.");
                await overlay.addLayer(kind, { src: url, label, kind: type, halo: kind === "boundaries" });
                if (!active) return;
            }
            if (roi.roi && roi.roi.length >= 3) {
                overlay.setOutline({ points: fitPoints, cuts: roi.cut_edges, editable: false, label: roi.roi_edited ? "수정한 ROI" : "자동 ROI" });
            }
            if (im.analysis === "joint" && roi.bond) {
                overlay.setBond({ y0: roi.bond.y0, slope: roi.bond.slope, state: roi.bond.source || roi.bond.state, editable: false });
            }
            overlay.fit();
            paired=true;
            mirror(overlay,raw,overlay.getView());
            if (!stale) status.hidden = true;
        } catch (err) {
            if (active && !stale) status.textContent = err.message + " 이미지 줄을 다시 눌러 주세요.";
        }
    }

    if (result.process) {
        const grid = h("div", { class: "res-stage-grid" });
        const counts = result.process;
        const steps = processSteps(counts.method_label || "Canny", counts.contrast_label || "기본 CLAHE");
        const isolated = counts.unseeded_regions > 0
            ? " (씨앗이 닿지 않은 고립 영역 " + counts.unseeded_regions.toLocaleString() + "개 포함)"
            : "";
        const details = h("details", { class: "res-process" },
            h("summary", { text: "결정립 분할 과정 보기" }),
            h("p", { text: "Watershed 씨앗 " + counts.seeds.toLocaleString() + "개 · 최종 측정 영역 " + counts.final_regions.toLocaleString() + "개" + isolated }),
            grid);
        let loaded = false;
        details.addEventListener("toggle", async () => {
            if (!details.open || loaded || !active) return;
            loaded = true;
            clear(grid);
            const panels = steps.map(([name]) => {
                const frame = h("div", { class: "res-stage-frame", style: { aspectRatio: im.width + " / " + im.height } });
                grid.appendChild(h("figure", {}, h("figcaption", { text: name }), frame));
                return frame;
            });
            const results = await Promise.all(steps.map(async ([name, kinds], i) => {
                const urls = await Promise.all(kinds.map(get));
                if (!active) return false;
                if (urls.some((url) => !url)) {
                    panels[i].textContent = stale ? "이전 분석의 그림입니다. 현재 결과를 확인하세요." : "그림을 읽지 못했습니다. 접었다가 다시 열어 주세요.";
                    return false;
                }
                urls.forEach((src, j) => panels[i].appendChild(h("img", { src, alt: j ? "" : name })));
                return true;
            }));
            loaded = results.every(Boolean);
        });
        el.appendChild(details);
    }
    compare();
    return {
        el,
        destroy() {
            active = false;
            raw.destroy();
            overlay.destroy();
            cache.release();
        }
    };
}
