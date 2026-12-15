import { h } from "../../lib/dom.js";
import { errorText, saveBlob } from "../../lib/api.js";
import { resultHeaders } from "../shared/images.js";
import { boundary, GrainEdits } from "./grain-edits.js";
import { createJob, readJob, restoreJob, previewProposal } from "./label-exchange.js";

const modes = [
    ["split", "경계 그리기", "나눌 grain 내부를 클릭하고, 양쪽 기존 경계까지 선을 한 번에 그리세요."],
    ["loop", "닫힌 grain 그리기", "한 grain 안에서 새 결정립의 둘레를 따라 드래그하세요. 손을 떼면 시작점과 이어서 내부를 나눕니다."],
    ["merge", "grain 합치기", "같은 결정립으로 볼 두 이웃 grain의 내부를 차례로 클릭하세요."],
    ["weak", "약한 경계", "희미하지만 확실한 경계를 따라 칠하세요. 현재 경계에 닿은 픽셀만 파란색으로 표시합니다."],
    ["unknown", "불확실", "판단하기 어려운 부분 전체를 칠하세요. 주황색 영역은 경계 학습에서 제외합니다."],
    ["erase", "표시 지우기", "불확실 또는 약한 경계 표시를 지울 부분을 칠하세요."],
    ["outside", "Cu 바깥 제외", "패드 외부나 명확한 공극을 칠해 grain 학습 영역에서 제외하세요. 실행 취소로 되돌릴 수 있습니다."],
    ["pan", "이동", "영상을 끌어서 이동하세요."],
];
const button = (text, click) => h("button", {type:"button", class:"ui-btn", text, on:{click}});
const option = (value, text) => h("option", {value, text});
const label = (text, input) => h("label", {}, text, input);
const ink = { outside:[0,0,0,130], uncertain:[255,157,0,170], weak:[50,172,255,255],
    edge:[22,226,157,230], selected:[226,80,219,90] };
const splitNames = {train:"훈련", tune:"검증", test:"최종 평가"};

// options.split fixes the dataset split and options.die fills the Die ID.
// options.assist === false hides the DS U-Net draft and agent proposals, so the labels stay independent of the model.
// options.conflict({die, original, source}) returns a reason that blocks saving, or "".
export function openGrainEditor(api, im, onSample, options = {}) {
    const headers = resultHeaders(options.resultVersion);
    const assist = options.assist !== false;
    const title = options.split ? splitNames[options.split]+" 데이터 만들기" : "학습 데이터 생성";
    const dlg = h("dialog", {class:"grain-editor", "aria-label":title});
    const canvas = h("canvas", {tabIndex:0,"aria-label":"Cu 원본과 교정 경계"});
    const host = h("div", {class:"ge-stage"}, canvas);
    const hint = h("p", {class:"ge-help"});
    const message = h("p", {class:"ge-status", role:"status"});
    const controls = h("div", {class:"ge-row"});
    const nav = h("div", {class:"ge-row"});
    const modeButtons = new Map();
    let pendingZip=null, edits=0, noEdges=false;
    const quality=h("p",{class:"ge-quality"});
    const single=h("input",{type:"checkbox"});
    const singleRow=label("이 범위에는 표시할 결정립 경계가 없습니다 ",single);
    singleRow.hidden=true;
    const confirmReview = h("input", {type:"checkbox"});
    const die = h("input", {placeholder:"예: W03-D17", maxlength:"80", size:"13", value:options.die ?? im.die_id ?? ""});
    const split = h("select", {}, option("", "선택"), option("train","훈련"), option("tune","검증"), option("test","최종 평가"));
    split.value = options.split ?? "";
    const radius = h("select", {}, ...[1,3,6,12,24].map(n => option(n, String(n)+" px")));
    radius.value = "6";
    const overlays = h("input", {type:"checkbox", checked:true});
    const scaleInput = () => h("input",{type:"number",min:"0.000001",max:"1000000",step:"any",placeholder:"nm/px"});
    const pxW = scaleInput(), pxH = scaleInput();
    const scaleRow = h("div",{class:"ge-row ge-scale",hidden:true},label("가로 nm/px ",pxW),label("세로 nm/px ",pxH));
    const cnnButton = button("DS U-Net 초안 보기",previewCnn);
    const guide = h("details",{class:"ge-guide"},h("summary",{text:"경계 판독 기준 · Kumar 외 (2026)"}),
        h("p",{text:"논문 §2.3 · Grain IQ는 이온 채널링 영상의 명암 전이를 추적하고 원본에 윤곽을 겹쳐 검토합니다. 접합면을 가로질러 이어지는 grain도 원본의 연속성을 따라가세요."}),
        h("p",{text:"이 데이터셋의 표기 · 희미해도 양쪽 명암과 윤곽이 이어지면 경계를 그린 뒤 ‘약한 경계’로 칠하세요. 줄무늬·노이즈와 구분이 어려운 부분은 ‘불확실’로 칠합니다. 분해되는 쌍정 띠는 양쪽 경계를 각각 추적하세요."}),
        h("p",{text:"초록 = grain 경계 · 파랑 = 확인한 약한 경계 · 주황 = 학습 제외. 원본 비교는 ‘라벨 보기’를 끄거나 스페이스바를 누르세요. DOI 10.3390/nano16211424"}));
    const save = button(options.split ? splitNames[options.split]+" 데이터로 저장" : "학습 샘플 ZIP 저장", exportSample);
    save.classList.add("ge-save");
    const saveHint = h("p", {class:"ge-save-hint", "aria-live":"polite"});
    const savedRow = h("div",{class:"ge-row ge-saved",hidden:true},
        button("같은 영상에서 다른 범위 그리기", chooseRegion), button("완료하고 닫기", requestClose));
    const receipt=h("div",{class:"ge-row ge-receipt",hidden:true,role:"status"},
        h("p",{text:"파일 저장을 요청했습니다. 내려받은 ZIP을 확인할 때까지 편집 내용을 유지합니다."}),
        button("ZIP 다시 내려받기",()=>{if(pendingZip)saveBlob(pendingZip.file,pendingZip.filename);}),
        button("ZIP 파일을 확인했습니다",confirmDownload));
    const phases = h("ol", {class:"ge-phases"}, ...["범위 고르기","경계 그리기·확인","저장"].map(text => h("li", {text})));
    const jobFile = h("input", {type:"file",accept:".grainjob",hidden:true});
    const proposalFile = h("input", {type:"file",accept:".json",hidden:true});
    const jobSave = button("에이전트 작업 파일 저장", exportJob);
    const proposalOpen = button("교정안 불러오기", () => proposalFile.click());
    const compareDraft = h("input", {type:"checkbox",checked:true});
    const proposalRow = h("div", {class:"ge-row",hidden:true},
        label("교정안 미리보기 ",compareDraft), button("반영", () => finishPreview(true)),
        button("버리기", () => finishPreview(false)));
    const cliCommands = h("pre");
    const cliHelp = h("details", {}, h("summary",{text:"CLI 사용법"}),
        h("p",{text:"작업 파일을 저장한 폴더에서 실행하세요. 에이전트가 작성한 동작 배열을 UTF-8 operations.json으로 저장한 뒤 proposal.json을 불러오세요."}),
        cliCommands);
    const agentActions = h("details", {class:"ge-advanced",hidden:true}, h("summary",{text:"코드 에이전트 연동 (고급)"}),
        h("div", {class:"ge-row"}, jobSave, proposalOpen), cliHelp);
    guide.open = !!im.manual;
    const footer = h("div", {class:"ge-row ge-footer"},
        options.split ? h("strong", {class:"ge-split", text:splitNames[options.split]+" 데이터"}) : label("자료 용도 ", split),
        quality, label("Die ID ", die), singleRow, label("이 범위의 모든 경계를 확인했습니다 ", confirmReview), save, saveHint, receipt);
    const closeButton = button("닫기", requestClose);
    const jump=button("저장 항목으로",()=>{footer.scrollIntoView({block:"nearest"});die.focus();});
    jump.hidden=true;
    dlg.append(h("header", {}, h("h2", {text:title}), h("span", {text:options.displayName || im.file_name}), jump, closeButton), phases, guide,
        h("div", {class:"ge-body"}, h("div", {class:"ge-view"}, nav, host),
            h("div", {class:"ge-side"}, hint, controls, message, proposalRow, savedRow, scaleRow, footer, agentActions)),
        jobFile, proposalFile);
    const controller = new AbortController();
    const ctx = canvas.getContext("2d");
    let overview = null, model = null, imageLayer = null, markLayer = null;
    let preview = null;
    let bounds = null, mode = "crop", seed = null, pointer = null, busy = false, dirty = false;
    let zoom = 1, ox = 0, oy = 0, frame = 0;
    let undoButton, brushLabel;
    const width = () => model ? model.w : im.width;
    const height = () => model ? model.h : im.height;
    const status = text => { message.textContent = text; };
    const beforeUnload = e => { if (dirty || preview || pendingZip) { e.preventDefault(); e.returnValue = ""; } };

    function requestClose() {
        if (busy && model) return;
        if ((dirty || preview || pendingZip) && !window.confirm(pendingZip ? "ZIP 파일을 확인하지 않았습니다. 현재 교정을 버리고 닫을까요?" : "저장하지 않은 교정을 버리고 닫을까요?")) return;
        dlg.close();
    }
    dlg.addEventListener("cancel", e => { e.preventDefault(); requestClose(); });
    dlg.addEventListener("close", () => {
        controller.abort();
        observer.disconnect();
        cancelAnimationFrame(frame);
        window.removeEventListener("beforeunload", beforeUnload);
        overview?.close();
        dlg.remove();
    }, {once:true});
    function redraw() {
        if (frame) return;
        frame = requestAnimationFrame(() => { frame = 0; if (dlg.open) draw(); });
    }
    function fit() {
        if (!canvas.width || !canvas.height) return;
        zoom = Math.min(canvas.width/width(),canvas.height/height());
        ox = (canvas.width - width()*zoom)/2;
        oy = (canvas.height - height()*zoom)/2;
        redraw();
    }
    function magnify(factor, cx=canvas.width/2, cy=canvas.height/2) {
        const min = Math.min(canvas.width/width(), canvas.height/height());
        const next = Math.max(min/2, Math.min(Math.max(32,min), zoom*factor));
        const ratio = next/zoom;
        ox = cx - (cx-ox)*ratio; oy = cy - (cy-oy)*ratio; zoom = next;
        redraw();
    }
    function imagePoint(e, clamp) {
        const rect = canvas.getBoundingClientRect();
        const x = Math.floor(((e.clientX-rect.left)*canvas.width/rect.width-ox)/zoom);
        const y = Math.floor(((e.clientY-rect.top)*canvas.height/rect.height-oy)/zoom);
        if (!clamp && (x<0 || x>=width() || y<0 || y>=height())) return null;
        return [Math.max(0,Math.min(width()-1,x)), Math.max(0,Math.min(height()-1,y))];
    }
    function makeLayer() {
        const layer = document.createElement("canvas");
        layer.width = model.w; layer.height = model.h;
        return layer;
    }
    function rebuild(raw=false) {
        if (raw) {
            imageLayer = makeLayer();
            markLayer = makeLayer();
            const ic = imageLayer.getContext("2d"), pixels = ic.createImageData(model.w,model.h);
            for (let i=0; i<model.gray.length; i++) {
                const k = i*4, v = model.gray[i];
                pixels.data[k] = pixels.data[k+1] = pixels.data[k+2] = v;
                pixels.data[k+3] = 255;
            }
            ic.putImageData(pixels,0,0);
        }
        const mc = markLayer.getContext("2d"), pixels = mc.createImageData(model.w,model.h);
        const visible = preview && compareDraft.checked ? preview.draft : model;
        const selected = seed === null ? 0 : visible.ids[seed];
        let excluded=0, edges=0;
        for (let i=0; i<visible.ids.length; i++) {
            const id = visible.ids[i], edge = boundary(visible.ids,i,visible.w);
            if (!id || visible.flags[i]===1) excluded++;
            else if ((i%visible.w+1<visible.w && visible.ids[i+1] && visible.ids[i+1]!==id && visible.flags[i+1]!==1) ||
                (i+visible.w<visible.ids.length && visible.ids[i+visible.w] && visible.ids[i+visible.w]!==id && visible.flags[i+visible.w]!==1)) edges++;
            let color;
            if (!id) color = ink.outside;
            else if (visible.flags[i] === 1) color = ink.uncertain;
            else if (edge) color = visible.flags[i] === 2 ? ink.weak : ink.edge;
            else if (id === selected) color = ink.selected;
            if (color) pixels.data.set(color,i*4);
        }
        if(!preview){
            noEdges=edges===0;
            singleRow.hidden=!noEdges;
            quality.textContent="경계 "+edges.toLocaleString("ko-KR")+" px · 제외 "+(excluded*100/visible.ids.length).toFixed(1)+"% · 교정 작업 "+edits+"회"+
                (!im.manual?" · 학습 라벨만 바뀌며 현재 측정값은 유지됩니다.":"");
        }
        mc.putImageData(pixels,0,0);
        redraw();
    }
    function draw() {
        ctx.setTransform(1,0,0,1,0,0);
        ctx.fillStyle = "#202126";
        ctx.fillRect(0,0,canvas.width,canvas.height);
        ctx.setTransform(zoom,0,0,zoom,ox,oy);
        ctx.imageSmoothingEnabled = false;
        const base = model ? imageLayer : overview;
        if (base) ctx.drawImage(base,0,0,width(),height());
        if (model && overlays.checked && markLayer) ctx.drawImage(markLayer,0,0);
        if (!model && bounds) {
            ctx.strokeStyle = "#00f6a1"; ctx.lineWidth = 2/zoom;
            ctx.strokeRect(bounds.x,bounds.y,bounds.w,bounds.h);
        }
        if (pointer?.points) {
            const points = pointer.points;
            const brush = ["unknown","weak","erase","outside"].includes(mode);
            ctx.strokeStyle = mode === "unknown" ? "#ff9d00" : mode === "weak" ? "#57baff" : "#fff";
            ctx.lineWidth = brush ? 2*Number(radius.value)+1 : Math.max(1,2/zoom);
            ctx.lineCap = "round"; ctx.lineJoin = "round";
            ctx.beginPath(); ctx.moveTo(points[0][0]+0.5,points[0][1]+0.5);
            for (const [x,y] of points) ctx.lineTo(x+0.5,y+0.5);
            ctx.stroke();
        }
    }
    function endpoint() {
        return "/api/training/sample?" + new URLSearchParams({ref:im.ref,...bounds}).toString();
    }
    async function startRegion(whole, job=null) {
        if (busy || (!overview && !job)) return;
        if (job) bounds = job.bounds;
        if (whole) bounds = {x:0,y:0,w:im.width,h:im.height};
        if (!bounds) { status("원본에서 검토할 사각형을 드래그하세요."); return; }
        busy = true; status("선택 범위의 원본과 grain 번호를 불러오는 중입니다.");
        try {
            const response = await api.raw(endpoint(), {headers,signal:controller.signal});
            const buffer = await response.arrayBuffer();
            if (!dlg.open) return;
            model = new GrainEdits(bounds.w,bounds.h,buffer);
            edits=0;
            single.checked=false;
            invalidateReceipt();
            for (const [input,known] of [[pxW,model.meta.px_w_nm],[pxH,model.meta.px_h_nm]]) {
                input.value = known ?? ""; input.readOnly = !!known;
            }
            if (job) {
                restoreJob(model,job);
                model.agentAssisted = job.header.agent_assisted;
                if ((model.agentAssisted || model.cnnSeen) && split.value === "test" && !options.split) split.value = "";
            }
            rebuild(true);
            showTools();
            setMode("split");
            fit();
            status((model.meta.synthetic ? "합성 예시 · " : "") + bounds.w+" × "+bounds.h+" px · "+
                (im.manual ? "Cu 영역에서 나눌 곳을 클릭한 뒤 경계를 그리세요." : "초록은 현재 grain 경계입니다."));
        } catch (e) {
            model = imageLayer = markLayer = null;
            if (dlg.open) { chooseRegion(); status(errorText(e)); }
        } finally { busy = false; update(); }
    }
    function chooseRegion() {
        if (model && dirty && !window.confirm("저장하지 않은 교정을 버리고 검토 범위를 다시 선택할까요?")) return;
        model = imageLayer = markLayer = null;
        seed = bounds = preview = null; dirty = false; confirmReview.checked = false; mode = "crop";
        proposalRow.hidden = agentActions.hidden = scaleRow.hidden = savedRow.hidden = true;
        controls.replaceChildren(button("선택 범위로 시작", () => startRegion(false)), button("영상 전체로 시작", () => startRegion(true)),
            assist && button("작업 파일 이어 열기", () => jobFile.click()));
        invalidateReceipt(); jump.hidden=true;
        footer.hidden = true; hint.textContent = im.manual
            ? "왼쪽 원본의 Cu 안쪽에서 그릴 범위를 마우스로 드래그한 뒤 ‘선택 범위로 시작’을 누르세요. 처음에는 경계가 몇 개 들어가는 작은 범위가 쉽습니다."
            : "왼쪽 원본에서 검토할 범위를 드래그한 뒤 ‘선택 범위로 시작’을 누르세요. 선택 범위가 한 개의 학습 샘플이 됩니다.";
        status(""); fit(); update();
    }
    function setMode(next) {
        seed = null; mode = next; pointer = null;
        for (const [key,b] of modeButtons) b.setAttribute("aria-pressed",String(key === next));
        brushLabel.hidden = !["unknown","weak","erase","outside"].includes(next);
        hint.textContent = modes.find(item => item[0] === next)[2];
        status(""); rebuild();
    }
    function showTools() {
        controls.replaceChildren(); modeButtons.clear();
        const job = jobName();
        cliCommands.textContent = [
            ".\\cu-pad-grain.exe labels help",
            ".\\cu-pad-grain.exe labels inspect "+job,
            ".\\cu-pad-grain.exe labels extract "+job+" image original.png",
            ".\\cu-pad-grain.exe labels extract "+job+" overlay overlay.png",
            ".\\cu-pad-grain.exe labels propose "+job+" operations.json proposal.json",
        ].join("\n");
        for (const [key,name] of modes) {
            if (key === "outside" && !im.manual) continue;
            const b = button(name, () => setMode(key));
            modeButtons.set(key,b); controls.append(b);
        }
        brushLabel = label("붓 반경 ",radius);
        undoButton = button("실행 취소", () => {
            if (busy || !model.undo()) return;
            seed = null; changed("마지막 교정을 취소했습니다.");
        });
        controls.append(brushLabel, undoButton, label("라벨 보기 ",overlays), button("범위 다시 선택", chooseRegion));
        if (assist) controls.append(cnnButton);
        scaleRow.hidden = !im.manual;
        jump.hidden=false;
        footer.hidden = false;
        agentActions.hidden = !assist;
        update();
    }
    function missing() {
        if (!model) return [];
        const reasons = [];
        if(noEdges && !single.checked)reasons.push("경계가 없는 범위인지 확인");
        if (!scaleReady()) reasons.push("가로·세로 nm/px 입력");
        if (!split.value) reasons.push("자료 용도 선택");
        if (!die.value.trim()) reasons.push("Die ID 입력");
        if (!confirmReview.checked) reasons.push("‘모든 경계를 확인했습니다’ 체크");
        if ((!im.manual || model.agentAssisted || model.cnnSeen) && split.value === "test") reasons.push("초안을 본 범위는 최종 평가로 저장할 수 없음");
        const conflict = options.conflict?.({die:die.value.trim(), original:model.meta.original_sha256, split:split.value,
            key:[model.meta.original_sha256,bounds.x,bounds.y,bounds.w,bounds.h].join("/"),
            pixels:model.meta.image_pixels_sha256, condition:model.meta.condition,
            source:model.meta.synthetic ? "synthetic" : "real"});
        if (conflict) reasons.push(conflict);
        return reasons;
    }
    function update() {
        const locked = busy || !!preview;
        const reasons = missing();
        const phase = !model ? 0 : reasons.length ? 1 : 2;
        [...phases.children].forEach((item, i) => i === phase ? item.setAttribute("aria-current","step") : item.removeAttribute("aria-current"));
        saveHint.textContent = reasons.length ? "저장하려면 · "+reasons.join(" · ") : "저장할 준비가 됐습니다.";
        if (undoButton) undoButton.disabled = locked || !model?.history.length;
        save.disabled = locked || !model || reasons.length > 0 || !!pendingZip;
        if(pendingZip)saveHint.textContent="ZIP 다운로드를 확인한 뒤 아래에서 완료하세요.";
        single.disabled=locked;
        split.querySelector('option[value="test"]').disabled = !im.manual || !!(model?.agentAssisted || model?.cnnSeen);
        jobSave.disabled = proposalOpen.disabled = locked || split.value === "test";
        proposalRow.hidden = !preview;
        closeButton.disabled = busy && !!model;
        for (const el of [...controls.querySelectorAll("button, select, input"),die,split,confirmReview]) {
            if (el !== undoButton) el.disabled = locked;
        }
        cnnButton.disabled = locked || split.value === "test" || !scaleReady();
        pxW.disabled = pxH.disabled = locked;
    }
    function scaleReady() {
        return [pxW,pxH].every(input => input.valueAsNumber > 0 && input.validity.valid);
    }
    async function previewCnn() {
        if (!model || cnnButton.disabled) return;
        if (!model.ids.some(Boolean)) { status("Cu 영역이 남아 있는 범위를 선택하세요."); return; }
        busy = true; update(); status("기존 전처리 → DS U-Net 경계 추론 → Watershed 초안 계산 중…");
        try {
            const response = await api.raw("/api/annotation/cnn?"+new URLSearchParams({w:pxW.value,h:pxH.value}),
                {method:"POST",body:await createJob(model,bounds,model.agentAssisted),signal:controller.signal});
            const bytes = await response.arrayBuffer();
            if (bytes.byteLength !== model.ids.length*4) throw Error("CNN 라벨 크기가 영상과 다릅니다.");
            const view = new DataView(bytes), draft = model.copyForPreview();
            let highest = 0;
            for (let i=0;i<model.ids.length;i++) {
                const id = view.getUint32(4*i,true);
                if ((id===0)!==(model.ids[i]===0) || id>model.ids.length) throw Error("CNN 결과와 Cu ROI가 다릅니다.");
                draft.ids[i] = id; highest=Math.max(highest,id);
            }
            for (let i=0;i<draft.flags.length;i++) if (draft.flags[i]===2 && !boundary(draft.ids,i,draft.w)) draft.flags[i]=0;
            draft.nextId = highest+1;
            invalidateReceipt();
            preview = {draft,origin:"cnn"}; model.cnnSeen = true; dirty = true; confirmReview.checked = false;
            seed = null; compareDraft.checked = overlays.checked = true; rebuild();
            status("DS U-Net 초안 · 미리보기를 껐다 켜서 현재 라벨과 비교하고 반영 여부를 선택하세요.");
        } catch(e) { status(errorText(e)); } finally { busy=false; update(); }
    }
    function invalidateReceipt(){
        pendingZip=null;
        receipt.hidden=true;
        savedRow.hidden=true;
    }

    function changed(text) {
        edits++;
        single.checked=false;
        invalidateReceipt();
        dirty = true; confirmReview.checked = false; savedRow.hidden = true; rebuild(); update(); status(text);
    }
    function jobName() {
        return "grain-"+model.meta.original_sha256.slice(0,12)+"-"+[bounds.x,bounds.y,bounds.w,bounds.h].join("-")+".grainjob";
    }
    async function exportJob() {
        if (!model || jobSave.disabled) return;
        busy = true; update(); status("현재 픽셀과 라벨을 작업 파일로 묶고 있습니다.");
        try {
            const blob = await createJob(model,bounds,model.agentAssisted);
            saveBlob(blob,jobName());
            status("작업 파일을 다운로드로 보냈습니다. CLI의 labels inspect 명령으로 읽을 수 있습니다.");
        } catch (e) { status(errorText(e)); }
        finally { busy = false; update(); }
    }
    function finishPreview(accept) {
        if (!preview) return;
        const {draft,origin} = preview;
        preview = null;
        if (accept && model.acceptDraft(draft,origin)) {
            changed((origin==="cnn" ? "DS U-Net 초안" : "에이전트 교정안")+"을 반영했습니다. 원본과 대조한 뒤 저장하세요.");
        } else {
            rebuild(); update(); status(accept ? "최종 픽셀 값이 같아 변경할 내용이 없습니다." : "교정안을 버렸습니다.");
        }
    }
    compareDraft.addEventListener("change", () => rebuild());
    proposalFile.addEventListener("change", async () => {
        const file = proposalFile.files[0]; proposalFile.value = "";
        if (!file || !model || proposalOpen.disabled) return;
        busy = true; update(); status("현재 라벨과 대조해 교정안을 미리 그리는 중입니다.");
        try {
            preview = await previewProposal(file,model,bounds);
            invalidateReceipt();
            seed = null; compareDraft.checked = overlays.checked = true;
            rebuild(); status("교정 동작 "+preview.changed+"개 · 미리보기 체크를 껐다 켜서 전후를 비교하세요.");
        } catch (e) { status(errorText(e)); }
        finally { busy = false; update(); }
    });
    jobFile.addEventListener("change", async () => {
        const file = jobFile.files[0]; jobFile.value = "";
        if (!file || busy || model) return;
        busy = true; update();
        try {
            const job = await readJob(file);
            if (!dlg.open) return;
            busy = false;
            await startRegion(false,job);
        } catch (e) { if (dlg.open) status(errorText(e)); }
        finally { busy = false; update(); }
    });

    function confirmDownload() {
        if(!pendingZip || busy || preview || !confirmReview.checked)return;
        try {
            onSample?.(pendingZip);
            dirty=false;
            pendingZip=null;
            receipt.hidden=true;
            savedRow.hidden=false;
            update();
            status(splitNames[split.value]+" ZIP 확인 완료"+(onSample?" · 현재 목록에 추가했습니다.":""));
            savedRow.querySelector("button:last-child").focus();
        } catch(e){status(errorText(e));}
    }

    async function exportSample() {
        if (busy || !model || save.disabled) return;
        busy = true; update(); status("교정 라벨과 원본 픽셀을 묶는 중입니다.");
        try {
            const body = model.exportBody({revision:model.meta.revision, reviewed:confirmReview.checked,
                die:die.value.trim(),split:split.value,agent_assisted:model.agentAssisted,
                no_boundary_confirmed:noEdges&&single.checked,edit_actions:edits,
                cnn_seen:model.cnnSeen,cnn_applied:model.cnnApplied,px_w_nm:pxW.valueAsNumber,px_h_nm:pxH.valueAsNumber});
            const res = await api.raw(endpoint(), {method:"POST",body,headers,signal:controller.signal});
            const file = await res.blob();
            const name = im.file_name.replace(/\.[^.]+$/, "").replace(/[\\/:*?"<>|]/g,"_");
            const kind = splitNames[split.value].replace(" ","");
            const filename=kind+"_"+name+"_"+[bounds.x,bounds.y,bounds.w,bounds.h].join("-")+"_labels.zip";
            pendingZip={noBoundary:noEdges,key:[model.meta.original_sha256,bounds.x,bounds.y,bounds.w,bounds.h].join("/"),file,filename,name:im.file_name,
                pixels:model.meta.image_pixels_sha256, condition:model.meta.condition,
                die:die.value.trim(),split:split.value,area:bounds.w+" × "+bounds.h,original:model.meta.original_sha256,
                source:model.meta.synthetic ? "synthetic" : "real"};
            dirty=true;
            receipt.hidden=false;
            saveBlob(file,filename);
            status("다운로드 요청 · "+filename);
            receipt.scrollIntoView({block:"nearest"});
        } catch (e) { status(errorText(e)); }
        finally { busy = false; update(); }
    }

    function selectGrain(p) {
        const i = p[1]*model.w+p[0], id = model.ids[i];
        if (!id) { status("Cu grain 안쪽을 클릭하세요."); return; }
        if (mode === "merge" && seed !== null) {
            if (model.ids[seed] === id) { seed = null; rebuild(); status("선택을 해제했습니다."); return; }
            try { model.merge(model.ids[seed],id); seed = null; changed("두 grain을 합쳤습니다."); }
            catch(e) { status(e.message); }
        } else {
            seed = i; overlays.checked = true; rebuild();
            status(mode === "merge" ? "합칠 이웃 grain을 클릭하세요." : "선택한 grain을 가로질러 경계를 그리세요.");
        }
    }
    canvas.addEventListener("pointerdown", e => {
        if (busy || !overview || pointer || ![0,1].includes(e.button)) return;
        canvas.focus({preventScroll:true});
        if (preview && e.button !== 1 && !e.altKey) return;
        if (mode === "pan" || e.button === 1 || e.altKey) {
            pointer = {id:e.pointerId,pan:true,x:e.clientX,y:e.clientY,ox,oy};
        } else {
            const p = imagePoint(e,false);
            if (!p) return;
            if (!model) pointer = {id:e.pointerId,first:p};
            else if (mode === "merge" || (mode === "split" && seed === null)) { selectGrain(p); return; }
            else { overlays.checked = true; pointer = {id:e.pointerId,points:[p]}; }
        }
        canvas.setPointerCapture(e.pointerId); e.preventDefault(); move(e);
    });
    function move(e) {
        if (!pointer || pointer.id !== e.pointerId) return;
        if (pointer.pan) {
            ox = pointer.ox + e.clientX-pointer.x; oy = pointer.oy + e.clientY-pointer.y;
        } else {
            const p = imagePoint(e,true);
            if (pointer.first) {
                const [x,y] = pointer.first;
                bounds = {x:Math.min(x,p[0]),y:Math.min(y,p[1]),w:Math.abs(x-p[0])+1,h:Math.abs(y-p[1])+1};
            } else {
                const prev = pointer.points[pointer.points.length-1];
                if (p[0] !== prev[0] || p[1] !== prev[1]) pointer.points.push(p);
            }
        }
        redraw();
    }
    canvas.addEventListener("pointermove", move);
    canvas.addEventListener("pointerup", e => {
        if (!pointer || pointer.id !== e.pointerId) return;
        move(e);
        const {points,first} = pointer; pointer = null; redraw();
        if (first) { status("선택 범위 "+bounds.w+" × "+bounds.h+" px · [선택 범위로 시작]을 누르세요."); return; }
        if (!points || !model) return;
        try {
            if (mode === "loop") {
                const [x,y] = points[0];
                if (points.length<3) throw Error("grain 둘레를 따라 닫힌 윤곽을 그리세요.");
                model.split(y*model.w+x,[...points,points[0]]); changed("닫힌 윤곽 안쪽을 별도 grain으로 표시했습니다.");
            } else if (mode === "split") {
                model.split(seed,points); seed = null; changed("경계를 추가해 두 grain으로 나눴습니다.");
            } else {
                const value = {unknown:1,weak:2,erase:0,outside:"outside"}[mode];
                if (model.brush(points,Number(radius.value),value)) changed("표시를 반영했습니다.");
                else status("변경된 픽셀이 없습니다.");
            }
        } catch(e) { status(e.message); }
    });
    canvas.addEventListener("pointercancel", () => { pointer = null; redraw(); });
    canvas.addEventListener("wheel", e => {
        e.preventDefault();
        const b = canvas.getBoundingClientRect();
        magnify(e.deltaY < 0 ? 1.25 : 0.8,e.clientX-b.left,e.clientY-b.top);
    }, {passive:false});
    overlays.addEventListener("change",redraw);
    for (const el of [die,split,confirmReview,single,pxW,pxH]) el.addEventListener("input",()=>{
        invalidateReceipt();
        if(el===pxW||el===pxH||el===split||el===die)confirmReview.checked=false;
        dirty=true;
        update();
    });
    let temporarilyHidden = false;
    dlg.addEventListener("keydown",e => {
        if (e.code==="Space" && !e.repeat && !e.target.closest("button,input,select,summary") && overlays.checked) {
            e.preventDefault(); temporarilyHidden=true; overlays.checked=false; redraw();
        }
    });
    const restoreOverlay = () => { if (temporarilyHidden) { temporarilyHidden=false; overlays.checked=true; redraw(); } };
    dlg.addEventListener("keyup",e => { if (e.code==="Space") restoreOverlay(); });
    window.addEventListener("blur",restoreOverlay,{signal:controller.signal});
    nav.append(button("화면 맞춤",fit),button("확대",() => magnify(1.5)),button("축소",() => magnify(1/1.5)),
        h("span", {text:"휠로 확대 · Alt+드래그로 이동"}));
    const observer = new ResizeObserver(() => {
        canvas.width = Math.max(1,host.clientWidth); canvas.height = Math.max(1,host.clientHeight); fit();
    });
    window.addEventListener("beforeunload",beforeUnload);
    document.body.append(dlg); dlg.showModal(); observer.observe(host);
    chooseRegion(); status("원본 미리보기를 불러오는 중입니다.");
    api.getBlob((im.manual ? "/api/annotation/overview?" : "/api/image?")+new URLSearchParams({ref:im.ref,kind:"base",max:"1600"}),{headers,signal:controller.signal})
        .then(blob => createImageBitmap(blob)).then(bitmap => {
            if (!dlg.open) { bitmap.close(); return; }
            overview = bitmap; status(""); redraw();
        }).catch(e => { if (dlg.open) status(errorText(e)); });
    return dlg;
}
