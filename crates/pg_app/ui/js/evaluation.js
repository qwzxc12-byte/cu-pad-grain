import { errorText } from "./lib/api.js";
import { framedBlob } from "./screens/results/grain-edits.js";
import { readReviewedSamples, validateSamples } from "./screens/results/reviewed-sample.js";
import { checkpointChoices, checkpointIssue, checkpointLabel, FINAL_CU } from "./screens/shared/edge-sensitivity.js";
import { mountEvaluationReport } from "./evaluation-report.js";

const el = id => document.getElementById(id);
const sides = ["before","after"];
const fields = {before:"기준",after:"후보"};
const lastLine = log => (log || "").trim().split(/\r?\n/).pop().replace(/^(?:ValueError|RuntimeError):\s*/,"");

export function sampleSummary(rows) {
    const count = s => rows.filter(r=>r.split===s).length;
    const test = rows.filter(r=>r.split==="test");
    const dies = new Set(test.map(r=>r.die.normalize("NFKC").trim().toLowerCase()));
    return {
        complete: ["train","tune","test"].every(s=>count(s)>0),
        text: (rows[0]?.source==="synthetic" ? "합성 · " : rows.length ? "실측 · " : "")+
            "훈련 "+count("train")+"장 · 검증 "+count("tune")+"장 · 최종 평가 "+test.length+"장 ("+dies.size+" Die)"
    };
}

export function baselineKey(job, catalog, pair) {
    if (job.state==="done" && job.result?.checkpoint_architecture) {
        return catalog.includes(job.checkpoint) ? "catalog:"+job.checkpoint : "";
    }
    const key = pair ? "r3-ds384.pt" : "r3-convnext384.pt";
    return catalog.includes(key) ? "catalog:"+key : "";
}

export function mountEvaluation(api, context, onBusy) {
    const showReport = mountEvaluationReport(api);
    const page = el("evaluation-view");
    const source = el("eval-source");
    const mode = el("eval-mode");
    const setup = el("eval-setup");
    const start = el("eval-start");
    const picker = el("eval-dataset");
    let selected = [], loading = false, badDataset = "", busy = false, waiting = true;
    let chosenSource = false, chosenMode = false, activeRun = "", listKey = "";
    let pending = false, pollTimer, pollController;
    const manual = new Set();

    function message(text, focus=false) {
        const box = el("eval-error");
        box.hidden = !text;
        box.textContent = text;
        if (text && focus && !page.hidden) box.focus();
    }

    function choices({files, job}) {
        const trained = job.state==="done" && job.result?.checkpoint_architecture && job.id;
        if (!chosenMode && trained) mode.value = job.result.validation?.postprocessing==="r3_ds_pair" ? "pair" : "s5";
        const pair = mode.value==="pair";
        const key = JSON.stringify([files,trained,pair]);
        if (key===listKey) return;
        listKey = key;
        const catalog = checkpointChoices(files, pair);
        for (const side of sides) {
            const box = el("eval-"+side);
            const choices = catalog.map(k=>new Option(checkpointLabel(k),"catalog:"+k));
            const runKey = "training:"+job.id;
            if (trained && (!pair || job.result.validation?.postprocessing==="r3_ds_pair")) {
                choices.unshift(new Option("이번 학습 결과 · "+job.result.architecture+" · "+job.result.best_epoch+" epoch",runKey));
            }
            const previous = box.value;
            const base = baselineKey(job, catalog, pair);
            const preferred = side==="before" ? base :
                !trained && pair && catalog.includes(FINAL_CU) ? "catalog:"+FINAL_CU : runKey;
            const next = manual.has(side) ? previous : preferred;
            box.replaceChildren(new Option("가중치 선택",""),...choices,new Option("내 PC에서 .pt 열기","file"));
            box.value = [...box.options].some(o=>o.value===next) ? next : manual.has(side) ? "" : "file";
        }
        el("eval-method").textContent = pair ? "같은 영상으로 비교합니다. 0.4.33은 영상 특성에 따라 학습 모델을 선택하며 영역 쌍 병합 시 문턱은 0.40입니다." :
            "각 가중치에 저장된 경계 임계값을 적용합니다. 최종 평가 영상으로 임계값을 조절하지 않습니다.";
    }

    function update() {
        const ctx = context();
        if (!chosenSource && !picker.files.length) source.value = ctx.samples.length ? "samples" : "dataset";
        if (!busy && ctx.job.state!=="connecting") choices(ctx);
        const saved = source.value==="dataset";
        el("eval-upload").hidden = !saved;
        el("eval-manage").hidden = saved;
        const rows = saved ? selected : ctx.samples;
        const summary = sampleSummary(rows);
        const empty = rows.filter(row=>row.split==="test"&&row.noBoundary).length;
        if(empty)summary.text+=" · 검수 경계 없음 "+empty+"장";
        el("eval-counts").textContent = saved && loading ? "ZIP을 확인하고 있습니다." :
            saved && badDataset ? badDataset : summary.text;
        let issue = "";
        if (ctx.job.state==="running" || ctx.submitting) issue = "학습을 마친 뒤 평가할 수 있습니다.";
        else if (ctx.job.state==="connecting") issue = ctx.job.error || "학습 상태를 확인하고 있습니다.";
        else if (ctx.checking || waiting) issue = "환경과 실행 상태를 확인하고 있습니다.";
        else if (ctx.gpuUnavailable) issue = "GPU를 사용할 수 없습니다. 상단 AI 환경에서 문제를 확인하고 다시 진단하세요.";
        else if ((saved && loading) || (!saved && ctx.importing)) issue = "자료를 불러오고 있습니다.";
        else if (saved && (!picker.files[0] || badDataset)) issue = "저장한 데이터셋 ZIP을 선택하세요.";
        else if (!summary.complete) issue = "훈련·검증·최종 평가 자료가 모두 필요합니다.";
        else if (empty && empty===rows.filter(row=>row.split==="test").length) issue = "최종 평가 사진에 검수 경계가 없습니다. 경계를 검수한 사진을 추가하세요.";
        for (const side of sides) {
            const id = "eval-"+side;
            const value = el(id).value;
            const f = el(id+"-file").files[0];
            el(id+"-upload").hidden = value!=="file";
            if (!issue && value.startsWith("catalog:")) issue = checkpointIssue(value.slice(8));
            if (!issue && (!value || value==="file" && (!f?.size || !/\.pt$/i.test(f.name)))) {
                issue = fields[side]+" 모델에 사용할 .pt 가중치를 선택하세요.";
            }
        }
        const noBase = ctx.job.state==="done" && ctx.job.result?.checkpoint_architecture && !el("eval-before").value;
        const incompatible = ctx.job.result?.checkpoint_architecture && mode.value==="pair" && ctx.job.result.validation?.postprocessing!=="r3_ds_pair";
        el("eval-scope").textContent = incompatible ? "이번 학습 결과는 S5에서 선택할 수 있습니다. 영역 쌍 병합에 쓸 후보를 직접 고르세요." : noBase ?
            "이번 학습의 시작 가중치가 이 방식의 비교 목록에 없습니다. 기준 모델을 직접 선택하세요." :
            "최종 평가용 수동 라벨만 채점합니다. 모델과 분석 기본값은 그대로 유지됩니다.";
        el("eval-inputs").disabled = busy;
        start.disabled = busy || !!issue;
        start.textContent = busy ? "평가 진행 중…" : "최종 평가 시작";
        const same = el("eval-before").value===el("eval-after").value && el("eval-before").value!=="file";
        el("eval-why").textContent = busy ? "" : issue || (same ? "같은 모델입니다. 반복 측정도 평가 이력에 남습니다." : "훈련과 검증 자료는 분할 이력만 대조합니다.");
    }

    function setBusy(value) {
        if (busy!==value) {
            busy = value;
            onBusy(value);
        }
        update();
    }

    function progress(text) {
        el("eval-progress").hidden = !text;
        el("eval-state").textContent = text;
        const match = text.match(/(기준|후보) 모델 채점 (\d+)\/(\d+)/);
        if (match) el("eval-bar").value = ((match[1]==="후보" ? 1 : 0)+Number(match[2])/Number(match[3]))/2;
        else el("eval-bar").removeAttribute("value");
    }

    async function refresh() {
        if (pending) return;
        clearTimeout(pollTimer);
        pollController?.abort();
        pollController = new AbortController();
        const signal = pollController.signal;
        try {
            const state = await api.get("/api/evaluation/status",{signal});
            if (signal.aborted) return;
            if (waiting && !el("eval-refresh").hidden) message("");
            waiting = false;
            el("eval-refresh").hidden = true;
            const changed = state.id!==activeRun || busy;
            activeRun = state.id || "";
            const wasBusy = busy;
            setBusy(state.state==="running");
            progress(busy ? lastLine(state.log) || "두 모델을 준비하고 있습니다." : "");
            if (busy) {
                showReport(null);
                pollTimer = setTimeout(refresh,1000);
            } else if (state.state==="done" && changed) {
                message("");
                setup.open = false;
                showReport(state,wasBusy && !page.hidden);
            } else if (state.state==="idle") {
                showReport(null);
            } else if (state.state==="failed" && changed) {
                setup.open = true;
                showReport(null);
                message(lastLine(state.log) || "평가가 중단됐습니다. 모델과 검수 자료를 확인하세요.",wasBusy);
            }
        } catch (error) {
            if (signal.aborted) return;
            waiting = true;
            progress("");
            message("평가 상태를 확인하지 못했습니다. "+errorText(error));
            el("eval-refresh").hidden = false;
            if (busy) pollTimer = setTimeout(refresh,3000);
            update();
        }
    }

    function requestBody() {
        const saved = source.value==="dataset";
        const rows = saved ? selected : context().samples;
        validateSamples(rows);
        if (!sampleSummary(rows).complete) throw Error("훈련·검증·최종 평가가 모두 있어야 합니다.");
        const parts = saved ? [picker.files[0]] : rows.map(row=>row.file);
        const header = {mode:mode.value,source:source.value,sizes:parts.map(file=>file.size)};
        for (const side of sides) {
            const value = el("eval-"+side).value;
            if (value==="file") {
                const file = el("eval-"+side+"-file").files[0];
                if (!file?.size || !/\.pt$/i.test(file.name)) throw Error(fields[side]+" 가중치 파일을 확인하세요.");
                header[side] = {kind:"file",name:file.name,size:file.size};
                parts.push(file);
            } else if (value.startsWith("training:")) {
                header[side] = {kind:"training",id:value.slice(9)};
            } else if (value.startsWith("catalog:")) {
                header[side] = {kind:"catalog",key:value.slice(8)};
            } else throw Error(fields[side]+" 모델을 선택하세요.");
        }
        const body = framedBlob(header,parts);
        if (body.size>1024**3) throw Error("ZIP과 선택한 파일의 합계가 1 GiB를 넘습니다. 큰 자료는 배포 폴더의 compare 명령으로 평가하세요.");
        return body;
    }

    el("eval-form").addEventListener("submit",async event=>{
        event.preventDefault();
        if (start.disabled || busy || pending) return;
        message("");
        try {
            const body = requestBody();
            pending = true;
            pollController?.abort();
            clearTimeout(pollTimer);
            setBusy(true);
            progress("자료와 가중치를 이 PC에서 확인하고 있습니다.");
            const started = await api.postBytes("/api/evaluation/start",body);
            activeRun = started.id;
            showReport(null);
        } catch (error) {
            setBusy(false);
            progress("");
            message(errorText(error),true);
            if (error.status===409) pollTimer = setTimeout(refresh,500);
            return;
        } finally { pending = false; }
        await refresh();
    });

    picker.addEventListener("change",async ()=>{
        const file = picker.files[0];
        selected = [];
        badDataset = "";
        loading = !!file;
        message("");
        update();
        if (!file) return;
        try {
            const rows = await readReviewedSamples(file);
            if (file!==picker.files[0]) return;
            validateSamples(rows);
            selected = rows;
        } catch (error) {
            if (file!==picker.files[0]) return;
            badDataset = "ZIP 확인 실패";
            message(error instanceof SyntaxError || error instanceof RangeError ?
                "ZIP의 목록을 읽을 수 없습니다. 데이터셋 관리에서 파일을 다시 저장하세요." :
                error.message || "세 분할을 포함한 데이터셋 ZIP을 선택하세요.", true);
        } finally {
            if (file===picker.files[0]) { loading=false; update(); }
        }
    });
    source.addEventListener("change",()=>{ chosenSource=true; message(""); update(); });
    mode.addEventListener("change",()=>{ chosenMode=true; message(""); update(); });
    for (const side of sides) {
        el("eval-"+side).addEventListener("change",()=>{ manual.add(side); message(""); update(); });
        el("eval-"+side+"-file").addEventListener("change",()=>{ message(""); update(); });
    }
    el("eval-refresh").addEventListener("click",refresh);
    el("eval-from-training").addEventListener("click",()=>{
        const {job,samples} = context();
        if (busy) return;
        setup.open=true;
        if (job.result?.checkpoint_architecture) {
            manual.clear();
            listKey="";
            chosenMode=false;
        }
        if (sampleSummary(samples).complete) {
            chosenSource=true;
            source.value="samples";
        }
        update();
    });

    function navigate(focus) {
        const evaluation = location.hash==="#evaluation" || location.hash.startsWith("#ev-");
        page.hidden = !evaluation;
        el("training-view").hidden = evaluation;
        for (const key of ["training","evaluation"]) {
            const link = el(key+"-link");
            if (key===(evaluation ? "evaluation" : "training")) link.setAttribute("aria-current","page");
            else link.removeAttribute("aria-current");
        }
        if (focus && !location.hash.startsWith("#ev-")) {
            el(evaluation ? "evaluation-title" : "training-title").focus({preventScroll:true});
            window.scrollTo(0,0);
        }
        if (evaluation) {
            update();
            if (!location.hash.startsWith("#ev-")) refresh();
        }
    }
    window.addEventListener("hashchange",()=>navigate(true));
    window.addEventListener("focus",()=>{ if (!page.hidden || busy) refresh(); });
    window.addEventListener("pagehide",()=>{ clearTimeout(pollTimer); pollController?.abort(); });
    window.addEventListener("pageshow",e=>{ if (e.persisted) refresh(); });
    navigate(false);
    if (page.hidden || location.hash.startsWith("#ev-")) refresh();
    return {update};
}
