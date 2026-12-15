// 단면 관찰각은 정면에서 90°다. 목표 배율만 미리 계산하고 실제 보정값은 서버에서 받는다.
import { h } from "../../lib/dom.js";
import { imageNames } from "./images.js";

function scale(x) {
    return Number.isFinite(x) ? "×" + (x >= 1000 || x < 0.001 ? x.toPrecision(5) : x.toFixed(4)) : "미정";
}

export function angleSummary(im) {
    const c = im?.correction;
    if (im?.case !== "case2" || !Number.isFinite(c?.view_angle_deg)) return "";
    return "관찰각 " + c.view_angle_deg + "°" + (c.individual ? " (사진별)" : "") +
        " · 세로 적용 " + scale(c.factor) + (c.unverified ? " · 장비 보정 미확인" : "");
}

function photoScale(im) {
    const c = im.correction;
    const px = c.px_w_nm && c.px_h_nm
        ? [c.px_w_nm, c.px_h_nm].map(x => Number(x.toPrecision(6))).join(" × ") + " nm/px"
        : "픽셀 크기 필요";
    const stage = Number.isFinite(c.stage_tilt_deg) ? " · 스테이지 " + Number(c.stage_tilt_deg.toPrecision(5)) + "°" : "";
    const device = c.device + " " + scale(c.device_factor) +
        (c.device_angle_deg != null ? " (" + Number(c.device_angle_deg.toPrecision(5)) + "°)" : "") +
        (c.unverified || c.device_code === "user_yes" ? " 가정" : "") + (c.provisional ? " 잠정" : "");
    return [angleSummary(im), px, device + stage].join(" · ");
}

export function fibAngles(ui, post) {
    const rows = new Map();
    const summary = h("summary");
    const list = h("details", { class:"in-angles" }, summary);
    const current = h("p", {class:"in-angle-current", "aria-live":"polite"});
    const warning = h("p", {class:"in-angle-warning", role:"status"});
    const common = field("", "공통 관찰각");
    const el = h("div", {class:"in-fib", hidden:true},
        h("h3", {text:"FIB 세로 보정"}),
        h("p", {text:"단면과 빔 사이의 각도입니다. 정면은 90°입니다. 스테이지 기울기와 구분하세요. 목표 배율을 장비 보정 배율로 나눠 적용합니다."}),
        common.el, current, warning, list);

    function field(ref, name) {
        const input = h("input", {type:"number", class:"ui-input", min:0, max:90, step:"any",
            required:true, inputMode:"decimal", "aria-label":name + " (°)"});
        const info = h("span", {class:"in-angle-info", "aria-live":"polite"});
        const save = ui.button("적용", () => submit(false), {size:"small"});
        const reset = ui.button(ref ? "공통값 사용" : "52° 기본값", () => submit(true), {kind:"ghost", size:"small"});
        const title = h("span", {class:"in-angle-label", text:name});
        const row = h("div", {class:"in-angle-row", dataset:{ref}},
            h("label", {}, title, input, "°"), save, reset, info);
        let saved, individual = false, dirty = false, saving = false, failed = false;
        function preview() {
            const d = input.valueAsNumber;
            const target = 1 / Math.sin(d * Math.PI / 180);
            const valid = d > 0 && d <= 90 && Number.isFinite(target);
            input.setAttribute("aria-invalid", String(!valid || failed));
            save.disabled = saving || !valid || (!dirty && !failed && (!ref || individual));
            reset.disabled = saving || (!dirty && !failed && (ref ? !individual : saved === 52));
            info.textContent = failed ? "저장되지 않았습니다. 값을 확인한 뒤 다시 적용하세요."
                : !valid ? "0°보다 크고 90° 이하인 관찰각을 입력하세요."
                : (dirty ? "미적용 · " : ref ? (individual ? "사진별 · " : "공통 · ") : "") +
                    "세로 목표 " + scale(target);
            info.classList.toggle("in-angle-alert", failed || !valid || dirty);
            return valid;
        }
        function update(value, own, label) {
            saved = value;
            individual = own;
            if (label) {
                title.textContent = label;
                input.setAttribute("aria-label", label + " 관찰각 (°)");
            }
            if (!dirty) input.value = String(saved);
            preview();
        }
        async function submit(clear) {
            if (saving) return false;
            failed = false;
            if (!clear && !preview()) return false;
            const body = {angle_deg:clear ? null : input.valueAsNumber};
            if (ref) body.ref = ref;
            input.disabled = saving = true;
            preview();
            const result = await post("/api/fib-angle", body);
            input.disabled = saving = false;
            if (result?.view) {
                dirty = false;
                input.value = String(saved);
            } else {
                failed = true;
                dirty = true;
            }
            preview();
            return !failed;
        }
        input.addEventListener("input", () => {
            dirty = true;
            failed = false;
            preview();
        });
        function cancel() {
            dirty = failed = false;
            if (saved !== undefined) update(saved, individual);
        }
        input.addEventListener("keydown", e => {
            if (e.key === "Enter") { e.preventDefault(); submit(false); }
            if (e.key === "Escape") cancel();
        });
        return {el:row, update, input, cancel, pending:() => dirty || failed,
            apply:() => !failed && submit(false)};
    }

    function paint(view, images) {
        const photos = images.filter(im => im.case === "case2" && im.correction);
        const active = new Set(photos.map(im => im.ref));
        for (const [ref, row] of rows) {
            if (active.has(ref)) continue;
            row.el.remove();
            rows.delete(ref);
        }
        el.hidden = !photos.length;
        if (el.hidden) {
            common.cancel();
            list.open = false;
            return;
        }
        common.update(view.fib_angle_deg, false);
        const own = photos.filter(im => im.correction.individual).length;
        const names = imageNames(images, true);
        summary.textContent = "사진별 관찰각과 적용값 · 별도 지정 " + own + "/" + photos.length + "장";
        const factors = new Set(photos.map(im => scale(im.correction.factor)));
        const groups = new Map();
        const issues = new Set();
        for (const im of photos) {
            if (im.excluded) continue;
            if (!groups.has(im.condition)) groups.set(im.condition, new Set());
            const c = im.correction;
            groups.get(im.condition).add(c.unverified ? "unknown" :
                ["user_yes", "meta_on"].includes(c.device_code) ? "corrected" : "raw");
            if (im.calibration?.rotation_warning) issues.add("스캔 회전과 보정 방향을 확인하세요.");
            if (im.calibration?.notes?.length) issues.add("사진별 화소 크기 안내를 확인하세요.");
            if (c.provisional) issues.add("장비 보정 배율은 잠정값입니다.");
        }
        if ([...groups.values()].some(states=>states.size>1)) {
            issues.add("같은 조건에 장비 보정 상태가 다른 사진이 있습니다. 사진별 적용값을 확인하세요.");
        }
        warning.hidden = !issues.size;
        warning.textContent = [...issues].join(" ");
        current.textContent = photos.length === 1 ? photoScale(photos[0])
            : "공통값 사용 " + (photos.length - own) + "장 · " +
                (factors.size === 1 ? "세로 적용 " + [...factors][0] : "세로 적용 배율이 사진마다 다릅니다.");
        photos.forEach((im, i) => {
            let row = rows.get(im.ref);
            if (!row) {
                row = field(im.ref, names.get(im.ref));
                row.actual = h("p", {class:"in-angle-actual"});
                row.raw = h("p", {class:"in-angle-actual"});
                row.note = h("p", {class:"in-angle-warning"});
                row.el.append(row.actual, row.raw, row.note);
                rows.set(im.ref, row);
            }
            row.update(im.correction.view_angle_deg, im.correction.individual, names.get(im.ref));
            row.actual.textContent = photoScale(im);
            const cal = im.calibration;
            const raw = [cal?.stage_raw, cal?.pixel_raw].filter(Boolean);
            row.raw.hidden = !raw.length;
            row.raw.replaceChildren(...(raw.length ? [h("span",{text:"장비 원문 (단위 해석 잠정)"}),
                ...raw.map(text=>h("span",{text}))] : []));
            row.note.textContent = [cal?.rotation_warning, ...(cal?.notes || [])].filter(Boolean).join(" ");
            row.note.hidden = !row.note.textContent;
            const at = list.children[i+1];
            if (at !== row.el) list.insertBefore(row.el, at || null);
        });
    }

    async function flush() {
        if (el.hidden) return true;
        for (const row of [common, ...rows.values()]) {
            if (!row.pending() || await row.apply()) continue;
            if (row !== common) list.open = true;
            row.input.focus();
            ui.toast.info("FIB 관찰각을 확인한 뒤 적용하세요. Esc로 편집을 취소할 수 있습니다.");
            return false;
        }
        return true;
    }
    return {el, paint, flush};
}
