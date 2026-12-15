import { createApi, readToken, errorText, saveBlob } from "./lib/api.js";
import { h } from "./lib/dom.js";
import { framedBlob } from "./screens/results/grain-edits.js";
import { openGrainEditor } from "./screens/results/grain-editor.js";
import { imageNames } from "./screens/shared/images.js";
import { readReviewedSamples, conflict, validateSamples } from "./screens/results/reviewed-sample.js";
import { checkpointIssue, checkpointLabel, FINAL_CU } from "./screens/shared/edge-sensitivity.js";
import { mountEvaluation } from "./evaluation.js";
import { mountDiagnostics } from "./lib/diagnostics.js";

const api = createApi({token:readToken()});
let checkingEnvironment = true, gpuUnavailable = false, evaluating = false, checkpointKeys = [], evaluation;
const el = id => document.getElementById(id);
const splitNames = {train:"훈련", tune:"검증", test:"최종 평가"};
let importing = false, exporting = false;
const panelNames = {truth:"검증 라벨", "canny-40":"Canny 40", before:"학습 전 모델"};
const samples = new Map();
// 개인 자료를 브라우저 저장소에 자동 복제하지 않는다. 메모리 목록과 마지막 확인본을 비교한다.
let storedSet=[], requestedSet=null;
// 같은 원본·영역을 재교정해도 이전 ZIP의 저장 확인을 재사용하지 않는다.
const fileVersions = new WeakMap();
function versionOf(file) {
    if (!fileVersions.has(file)) fileVersions.set(file, Symbol());
    return fileVersions.get(file);
}
const inventory = () => Array.from(samples, ([key,item])=>[key,versionOf(item.file)]);
const sameSet = saved => saved && saved.length===samples.size &&
    saved.every(([key,version])=>samples.has(key) && versionOf(samples.get(key).file)===version);
window.addEventListener("beforeunload",event=>{
    if(importing||exporting||(samples.size&&!sameSet(storedSet))){
        event.preventDefault();
        event.returnValue="";
    }
});
const openers = [el("open-train"), el("open-tune"), el("open-test"), el("pick-free")];
let practice = null;
let step = 1;
let job = {state:"connecting"};
let initialized = false;
let submitting = false;
let pendingOpen = "";
let shownResult = null, savingModel = false;
let images = [];
let timer;
let pollController;
let loadedCatalog = false;

function modelRequest(id) {
    const value = el(id).value;
    const request = value.startsWith("checkpoint:") ? {model:"ds-unet", checkpoint:value.slice(11)} : {model:value};
    if (job.public_cu && request.model === "ds-unet" && el(id+"-public").checked) request.public_cu = true;
    return request;
}

function selectionNote(id) {
    const {model, checkpoint} = modelRequest(id);
    const goal = " 경계 F1과 약한 경계·크기별 재현율, 과병합·과분할, 측정 오차, 결정립 F1로 최적 epoch을 고릅니다.";
    if (checkpoint === FINAL_CU) return "시작 파일은 "+FINAL_CU+"입니다. 추가 학습 모델은 별도로 저장하며 최종 모델 원본은 유지합니다."+goal;
    if (checkpoint === "r3-ds384.pt") return "R3 DS 영역 쌍 병합(0.40 고정) 후 1·3·6·12화소 거리의 경계 보정 전후를 검증합니다."+goal;
    if (checkpoint?.startsWith("local/")) return "가중치를 확인한 뒤 호환 R3 DS는 영역 쌍 병합, 그 외에는 S5로 검증합니다."+goal;
    return (model === "local-unet" ? "처음부터 학습한 U-Net을" : "학습한 모델을")+" S5로 검증합니다."+goal;
}

function trainingIssue(id) {
    if (el(id).value === "ds-unet" && job.legacy_ds === false)
        return "기존 DS 가중치가 없습니다. 시작 가중치에서 다른 모델을 선택하거나 cu-ds-model 폴더의 DS.pt와 best-head.pt를 확인하세요.";
    if (el(id).selectedOptions[0]?.disabled) return "선택한 가중치를 찾을 수 없습니다. 사용할 모델을 다시 선택하세요.";
    return checkpointIssue(modelRequest(id).checkpoint);
}

async function refreshCheckpoints() {
    try {
        const {files} = await api.get("/api/learning/checkpoints");
        checkpointKeys = files;
        for (const id of ["w-model", "architecture"]) {
            const select = el(id);
            const previous = select.value;
            const recommended = files.includes(FINAL_CU) ? "checkpoint:"+FINAL_CU : previous;
            const options = [...select.options].filter(option => !option.value.startsWith("checkpoint:"));
            for (const key of files) {
                const name = key.startsWith("local/") ? "내 모델 · "+checkpointLabel(key) : checkpointLabel(key);
                options.push(new Option(name, "checkpoint:"+key));
            }
            if (previous.startsWith("checkpoint:") && !files.includes(previous.slice(11))) {
                const missing = new Option("선택한 가중치를 찾을 수 없습니다", previous);
                missing.disabled = true;
                options.push(missing);
            }
            select.replaceChildren(...options);
            select.value = loadedCatalog || select.dataset.chosen ? previous : recommended;
        }
        loadedCatalog = true;
        el("checkpoint-status").textContent = files.includes(FINAL_CU) ? "" :
            "선택 모델 0.4.33이 없습니다. 0.4.33에서 시작하려면 실행 파일 옆의 cu-0.4.33 폴더를 확인하세요.";
    } catch (error) {
        el("checkpoint-status").textContent = "가중치 목록을 읽지 못했습니다. "+errorText(error);
    }
    render();
}

const listOf = split => [...samples.values()].filter(sample => sample.split === split);
const diesOf = list => new Set(list.map(sample => sample.die.normalize("NFKC").trim().toLowerCase()));
const sourceOf = sample => sample.source === "synthetic" ? "synthetic" : "real";
const trainingKinds = () => new Set([...samples.values()].map(sourceOf));

function collectionError(error) {
    const box = el("split-error");
    box.hidden = !error;
    box.textContent = error?.message || "";
    if (error) {
        el("page-status").textContent = "";
        box.focus();
    }
}

function addSamples(items) {
    validateSamples([...samples.values(), ...items]);
    for (const item of items) samples.set(item.key, item);
    collectionError(null);
    el("result-status").textContent = "";
    if (items.some(s => s.split === "test")) el("test-panel").open = true;
}

function checks() {
    const train = listOf("train"), tune = listOf("tune");
    let issue = "";
    try { validateSamples([...samples.values()]); } catch (e) { issue = e.message; }
    return [
        [train.length > 0, "훈련 데이터 "+train.length+"개 · Die "+diesOf(train).size+"개", "2단계에서 훈련 데이터를 1개 이상 저장하세요."],
        [tune.length > 0, "검증 데이터 "+tune.length+"개 · Die "+diesOf(tune).size+"개", "3단계에서 검증 데이터를 1개 이상 저장하세요."],
        [!issue, "훈련·검증·최종 평가의 Die와 원본이 겹치지 않습니다.", issue],
    ];
}
const ready = () => checks().every(([ok]) => ok);

function reachable(n) {
    if (n === 4) return (listOf("train").length > 0 && listOf("tune").length > 0) || ["running","done","failed"].includes(job.state);
    if (n === 5) return job.state === "done";
    return true;
}

function go(n) {
    if (!reachable(n)) return;
    step = n;
    render();
    el("steps").scrollIntoView({block:"nearest"});
    el("p"+n+"-title").focus({preventScroll:true});
}

function setPractice(value) {
    practice = value;
    el("open-test").textContent = value ? "최종 평가 연습 영상 열기" : "최종 평가 원본 열기";
    for (const id of ["open-train","open-tune"]) el(id).textContent = value ? "연습 영상 열고 그리기" : "원본 열고 그리기";
}

function chooseStart(isPractice) {
    const others = [...samples.values()].filter(s => (sourceOf(s) === "synthetic") !== isPractice);
    if (others.length) {
        if (!window.confirm((isPractice ? "회사 원본" : "연습 영상")+" 샘플 "+others.length+"개를 목록에서 빼고 시작할까요?")) return;
        for (const sample of others) samples.delete(sample.key);
    }
    collectionError(null);
    setPractice(isPractice);
    go(2);
}

function collectSample(sample) {
    addSamples([sample]);
    if (practice === null) setPractice(sourceOf(sample) === "synthetic");
    render();
}

function editorConflict(sample) {
    if (!sample.split) return "";
    return conflict(samples.values(), sample);
}

function openingProblem(split, im) {
    const other = [...samples.values()].find(s => s.split !== split && s.original === im.ref.replace(/^raw-/, ""));
    if (other) return "이미 "+splitNames[other.split]+"에 쓴 원본입니다. 다른 영상을 여세요.";
    const kinds = trainingKinds();
    if (kinds.size && !kinds.has(im.synthetic ? "synthetic" : "real")) {
        return "연습 영상과 회사 원본은 함께 학습할 수 없습니다. 1단계에서 시작 방법을 다시 고르세요.";
    }
    return "";
}

function requestOpen(kind) {
    if (practice && kind !== "free") { openImage(kind, null); return; }
    pendingOpen = kind;
    el("original").click();
}

async function openImage(kind, file) {
    const status = el("status-"+kind);
    for (const button of openers) button.disabled = true;
    status.textContent = "원본 픽셀을 읽고 있습니다…";
    try {
        const im = file ? await api.postBytes("/api/annotation/original", file, {name:file.name})
            : await api.post("/api/annotation/example", {index:{train:0, tune:1, test:2}[kind]});
        const problem = kind === "free" ? "" : openingProblem(kind, im);
        if (problem) { status.textContent = problem; return; }
        const options = kind === "free" ? {conflict:editorConflict} : {split:kind, assist:kind === "train", conflict:editorConflict,
            die:practice ? {train:"연습-D1", tune:"연습-D2", test:"연습-D3"}[kind] : ""};
        openGrainEditor(api, im, collectSample, options)
            .addEventListener("close", () => el(kind === "free" ? "pick-free" : "open-"+kind).focus());
        status.textContent = im.file_name+" · "+im.width+" × "+im.height+" px";
    } catch (e) { status.textContent = errorText(e); }
    finally { for (const button of openers) button.disabled = false; }
}

function renderList(split) {
    const items = listOf(split);
    el("count-"+split).textContent = items.length+"개";
    el("empty-"+split).hidden = items.length > 0;
    el("list-"+split).replaceChildren(...items.map(item => h("li", {},
        h("span", {text:item.name+" · "+item.area+" px · Die "+item.die+(item.noBoundary?" · 검수 경계 없음":"")}),
        h("button", {type:"button", class:"ui-btn ui-btn--quiet", text:"목록에서 빼기",
            "aria-label":item.name+" "+item.area+" 목록에서 빼기",
            disabled:exporting || importing, on:{click:() => { samples.delete(item.key); collectionError(null); el("result-status").textContent = ""; el("page-status").textContent = splitNames[split]+" 샘플을 목록에서 뺐습니다. 저장된 파일은 유지됩니다."; render(); el("open-"+split).focus(); }}}))));
}

function stepSummary(n) {
    if (n === 1) return practice === null ? "" : practice ? "연습 영상" : "회사 원본";
    if (n === 2) return listOf("train").length+"개 저장";
    if (n === 3) return listOf("tune").length+"개 저장";
    if (n === 4) return {running:"진행 중", done:"완료", failed:"실패"}[job.state] ?? (reachable(4) ? "" : "훈련·검증 저장 후");
    return job.state === "done" ? "확인 가능" : "학습을 마친 뒤";
}

function stepDone(n) {
    return [practice !== null, listOf("train").length > 0, listOf("tune").length > 0, job.state === "done", false][n-1];
}

function render() {
    for (const button of el("steps").querySelectorAll("button")) {
        const n = Number(button.dataset.step);
        button.disabled = !reachable(n);
        if (n === step) button.setAttribute("aria-current","step"); else button.removeAttribute("aria-current");
        button.classList.toggle("is-done", stepDone(n));
        button.querySelector("small").textContent = stepSummary(n);
    }
    for (const panel of document.querySelectorAll("[data-panel]")) panel.hidden = Number(panel.dataset.panel) !== step;
    renderList("train");
    renderList("tune");
    renderList("test");
    el("split-summary").textContent = (samples.size?(trainingKinds().has("synthetic")?"합성 연습 · ":"실측 · "):"")+Object.keys(splitNames).map(k=>splitNames[k]+" "+listOf(k).length+"개").join(" · ");
    el("bundle-note").textContent = samples.size && ["train","tune","test"].every(k=>listOf(k).length)
        ? "세 분할을 포함한 ZIP으로 저장할 수 있습니다."
        : "진행 중에도 저장할 수 있습니다. 최종 비교에는 훈련·검증·최종 평가가 모두 필요합니다.";
    el("add-existing").disabled = importing || exporting;
    el("next-2").disabled = !listOf("train").length;
    el("why-2").textContent = listOf("train").length ? "" : "훈련 데이터를 1개 이상 저장하면 다음으로 갈 수 있습니다.";
    el("next-3").disabled = !reachable(4);
    el("why-3").textContent = reachable(4) ? "" : "검증 데이터를 1개 이상 저장하면 다음으로 갈 수 있습니다.";
    const tests = listOf("test").length;
    const noBoundary=[...samples.values()].filter(s=>s.split!=="test"&&s.noBoundary).length;
    el("checks").replaceChildren(...checks().map(([ok, good, fix]) => h("li", {class:ok ? "" : "is-bad", text:ok ? good : fix})),
        ...(noBoundary?[h("li",{class:"is-bad",text:"경계가 없는 훈련·검증 자료 "+noBoundary+"개가 있습니다. 단일 결정립인지 확인하세요."})]:[]),
        ...(tests ? [h("li", {class:"is-info", text:"최종 평가용 "+tests+"개는 이번 학습에 쓰지 않습니다."})] : []));
    el("bundle").disabled = !samples.size || importing || exporting;
    if(!sameSet(requestedSet))requestedSet=null;
    el("bundle-saved").hidden=!requestedSet;
    if(samples.size && !sameSet(storedSet)) el("bundle-note").textContent+=" 현재 구성은 아직 저장을 확인하지 않았습니다.";
    for (const id of ["w-model", "architecture"]) {
        const legacy = el(id).querySelector('option[value="ds-unet"]');
        legacy.disabled = job.legacy_ds === false;
        legacy.textContent = legacy.disabled ? "기존 DS U-Net · 가중치 없음" : "기존 DS U-Net · 기본 전이학습";
        const input = el(id+"-public");
        const enabled = job.public_cu && modelRequest(id).model === "ds-unet";
        el(id+"-public-row").hidden = !enabled;
        if (!enabled) input.checked = false;
        input.disabled = !enabled || submitting || job.state === "running";
        el(id+"-note").textContent = trainingIssue(id) || selectionNote(id);
    }
    const publicCount = 2*listOf("train").length;
    el("public-patch-count").textContent = el("w-model-public").checked
        ? "회차마다 최대 "+publicCount+"개를 추가합니다. "
        : "선택하지 않아 보조 패치를 추가하지 않습니다. ";
    renderJob();
    renderResult();
    updateAdvancedForm();
    evaluation?.update();
}

function progressOf(log) {
    const lines = log.trim().split(/\r?\n/);
    const epoch = [...log.matchAll(/epoch\s+0*(\d+)\/(\d+)/gi)].pop();
    if (/검증 점수/.test(lines[lines.length-1])) return ["검증 데이터로 현재 방식과 점수를 비교하는 중입니다.", null];
    if (epoch) return ["학습 중 · epoch "+epoch[1]+" / "+epoch[2], Number(epoch[1])/Number(epoch[2])];
    return ["영상을 전처리하고 학습을 준비하는 중입니다.", null];
}

function renderJob() {
    const running = job.state === "running";
    const log = job.log || "";
    el("w-model").disabled = submitting || running;
    const missingModel = trainingIssue("w-model");
    el("start").disabled = !!missingModel || evaluating || checkingEnvironment || gpuUnavailable || importing || submitting || running || !ready() || job.state === "connecting" || !el("w-epochs").validity.valid || el("w-model").selectedOptions[0]?.disabled;
    el("start").textContent = running ? "학습 진행 중…" : evaluating ? "최종 평가 진행 중…" : checkingEnvironment ? "AI 환경 진단 중…" : "GPU 학습 시작";
    el("start-why").textContent = job.state === "connecting" ? (job.error || "서버에 연결하는 중입니다.")
        : gpuUnavailable && !running ? "GPU를 사용할 수 없습니다. 상단 AI 환경에서 문제를 확인하고 다시 진단하세요."
        : missingModel && !running ? missingModel
        : !ready() && !running ? "위의 빠진 항목을 채우면 시작할 수 있습니다."
        : evaluating ? "최종 평가가 끝난 뒤 GPU 학습을 시작할 수 있습니다."
        : checkingEnvironment && !running ? "진단이 끝나면 GPU 학습을 시작할 수 있습니다."
        : !el("w-epochs").validity.valid ? "학습 반복 횟수를 1~1000 사이로 입력하세요." : "";
    el("progress-box").hidden = !["running","done","failed"].includes(job.state);
    const progress = el("progress");
    if (running) {
        const [text, value] = progressOf(log);
        el("state").textContent = text;
        if (value === null) progress.removeAttribute("value"); else progress.value = value;
    } else if (job.state === "done") {
        el("state").textContent = "학습을 마쳤습니다. 결과 보기를 누르세요.";
        progress.value = 1;
    } else if (job.state === "failed") {
        el("state").textContent = "학습에 실패했습니다 · "+(log.trim().split(/\r?\n/).pop() || "로그를 확인하세요.");
        progress.value = 0;
    }
    if (el("log").textContent !== log) {
        el("log").textContent = log;
        el("log").scrollTop = el("log").scrollHeight;
    }
    el("next-4").disabled = job.state !== "done";
}

const score = value => value === null || value === undefined ? "—" : value.toFixed(3);

function verdictText(trained, baseline) {
    if (![trained.count_error, trained.size_error, trained.instance_f1_50, baseline.count_error,
        baseline.size_error, baseline.instance_f1_50].every(Number.isFinite)) return "검증 결과에서 계산 가능한 지표를 확인하세요.";
    const changes = [["개수 오차", baseline.count_error - trained.count_error], ["중앙 직경 오차", baseline.size_error - trained.size_error],
        ["결정립 F1", trained.instance_f1_50 - baseline.instance_f1_50]];
    return "검증 결과 · "+changes.map(([label, delta]) => label+" "+(delta > 0 ? "개선" : delta < 0 ? "악화" : "동일")).join(", ")+".";
}

function epochComparison(info) {
    if (!info) return "";
    const r3 = "R3 선택 "+info.r3_best_epoch+" epoch";
    if (!info.s5_best_epoch) return r3+" · S5에서 개수와 직경을 모두 측정한 후보가 없습니다.";
    const both = r3+" · S5 선택 "+info.s5_best_epoch+" epoch";
    if (info.s5_best_is_r3_optimal == null) return both+" · S5 후보는 R3 측정 누락으로 비교할 수 없습니다.";
    if (info.r3_best_epoch === info.s5_best_epoch) return both+" · 두 방식의 선택이 같습니다.";
    if (info.s5_best_is_r3_optimal) return both+" · R3 지표가 같아 더 이른 epoch을 저장했습니다.";
    if (Number.isFinite(info.r3_loss_at_s5_best)) return both+" · 두 후보를 R3로 평가한 종합 손실은 각각 "
        + score(info.r3_loss_at_r3_best)+" 및 "+score(info.r3_loss_at_s5_best)+"입니다.";
    if (info.r3_error_reduction === 0) return both+" · 평균 오차가 같아 F1이 높은 후보를 저장했습니다.";
    const percent = value => (100*value).toFixed(2)+"%";
    return "R3 기준 개수·직경 평균 오차 · "+r3+" ("+percent(info.r3_error_at_r3_best)
        +") · S5 선택 "+info.s5_best_epoch+" epoch ("+percent(info.r3_error_at_s5_best)+")";
}

function renderSizes(result, rows, percent) {
    const validation = result.validation;
    const sizes = validation?.methods.trained.size_recall;
    el("validation-sizes").hidden = !sizes;
    if (!sizes) return;
    const bands = ["small", "middle", "large"];
    const digit = v => v.toLocaleString("ko-KR");
    const rate = value => Number.isFinite(value) ? (value*100).toFixed(2) : "—";
    const diameter = value => Number(value.toPrecision(6)).toLocaleString("ko-KR", {maximumSignificantDigits:6});
    el("size-cutoffs").textContent = "검증 라벨 " + digit(sizes.reviewed) + "개 기준 · 소형은 D10 " +
        diameter(sizes.d10_nm) + " nm 미만, 대형은 D90 " + diameter(sizes.d90_nm) +
        " nm 초과입니다. 경곗값과 같은 결정립은 중형에 포함합니다.";
    function band(s) {
        if (!s?.reviewed) return h("td", {text:"해당 없음"});
        return h("td", {}, percent(s.recall), h("small", {text:digit(s.matched)+" / "+digit(s.reviewed)}));
    }
    el("size-rows").replaceChildren(...rows.filter(([,m])=>m.size_recall).map(([name, m, cls]) => {
        const s = m.size_recall;
        return h("tr", {class:cls}, h("th",{scope:"row",text:name}),
            ...bands.map(key=>band(s[key])),
            h("td",{},percent(s.merged_rate),h("small",{text:digit(s.merged)+" / "+digit(s.predicted)})),
            h("td",{text:rate(s.merge_excess_rate)}), h("td",{text:rate(s.split_excess_rate)}));
    }));
    const history = result.validation_history || [];
    const best = history.find(x=>x.epoch===result.best_epoch);
    const old = validation.epoch_comparison?.error_only_best_epoch;
    const improvement = old && old !== result.best_epoch ? " 같은 이력에서 개수·직경 오차만 적용하면 "+old+" epoch이 선택됩니다." : "";
    const routes = best?.refinement_routes;
    const mode = best?.pair_refinement && best.pair_refinement !== "none" ?
        (routes ? " 여러 거리의 경계 보정 "+(routes.multiscale||0)+"장, 시작 R3 유지 "+
            ((routes.reference_texture||0)+(routes.reference_fragmentation||0))+"장입니다." : " 인접 화소 경계 보정을 적용했습니다.") : "";
    const weak = best?.weak_pixels ? "약한 경계 "+digit(best.weak_pixels)+"화소 · "+best.weak_dies+" Die" : "약한 경계 표식 없음";
    el("selection-note").textContent = best ? "선택한 "+best.epoch+" epoch의 종합 손실 "+score(best.selection_loss)+"."+mode+improvement
        +" 검증 경계 F1은 2화소 "+score(best.final_f1)+", 1화소 "+score(best.final_f1_1px)+"입니다. "+weak+"." : "";
    el("epoch-list").hidden = !history.length;
    el("epoch-list").open = false;
    el("epoch-rows").replaceChildren(...history.map(item => {
        const selected = item.epoch === result.best_epoch;
        const sizes = item.size_recall;
        const rule = item.pair_threshold == null ? "S5 "+score(item.threshold) :
            item.pair_refinement && item.pair_refinement !== "none" ? "R3 보정" : "R3";
        const values = [rule, score(item.selection_loss), score(item.final_f1), score(item.final_f1_1px),
            percent(item.final_weak_recall), percent(item.mean_count_size_error),
            ...bands.map(key=>percent(sizes?.[key]?.recall)), rate(sizes?.merge_excess_rate), rate(sizes?.split_excess_rate),
            score(item.instance_f1_50)];
        return h("tr",{class:selected?"is-trained":""},
            h("th",{scope:"row", text:item.epoch+(selected?" 선택":item.ecd_missing?" 제외":"")}),
            ...values.map(text=>h("td",{text})));
    }));
}

function renderResult() {
    const result = job.state === "done" ? job.result : null;
    el("directory").textContent = job.dir || "";
    el("model").disabled = !result || savingModel;
    el("eval-from-training").hidden = !result?.checkpoint_architecture;
    const id = result ? job.id : "";
    if (shownResult === id) return;
    shownResult = id;
    const image = el("result-image");
    if (image.hasAttribute("src")) {
        URL.revokeObjectURL(image.src);
        image.removeAttribute("src");
    }
    el("result-figure").hidden = true;
    el("result-table").hidden = true;
    el("result-rows").replaceChildren();
    el("epoch-rows").replaceChildren();
    el("epoch-note").hidden = true;
    el("validation-sizes").hidden = true;
    for (const field of ["verdict","result-note","ecd-note","model-status","model-fingerprint"]) el(field).textContent = "";
    if (!result) {
        el("verdict").textContent = job.state==="connecting" ? "학습 상태를 다시 확인하고 있습니다." : "완료한 학습 결과가 없습니다.";
        return;
    }
    el("model-fingerprint").textContent = "학습 기록 "+id+(result.model_sha256 ? " · 저장 모델 SHA-256 "+result.model_sha256 : "");
    const validation = result.validation;
    el("result-table").hidden = el("result-figure").hidden = !validation;
    if (!validation) {
        el("verdict").textContent = "검증 데이터 없이 학습했습니다. 점수를 보려면 3단계에서 검증 데이터를 만들고 다시 학습하세요.";
        el("result-note").textContent = "";
        el("ecd-note").textContent = "";
        return;
    }
    const {canny, before, trained} = validation.methods;
    const cutoff = value => Number.isFinite(value) ? " · 임계값 "+value.toFixed(2) : "";
    const percent = value => Number.isFinite(value) ? (100*value).toFixed(1)+"%" : "—";
    const pair = validation.postprocessing === "r3_ds_pair";
    const comparison = pair ? epochComparison(validation.epoch_comparison) : "";
    el("epoch-note").textContent = comparison;
    el("epoch-note").hidden = !comparison;
    const startName = job.checkpoint ? checkpointLabel(job.checkpoint) :
        pair ? "R3 DS" : result.checkpoint || result.architecture;
    const rows = [["Canny 40", canny, ""], ["학습 전 "+startName+cutoff(validation.before_threshold), before, ""],
        ["학습 후 "+(job.checkpoint ? startName+" 기반" : result.architecture)+cutoff(validation.threshold), trained, "is-trained"]].filter(row => row[1]);
    el("result-rows").replaceChildren(...rows.map(([name, m, cls]) => h("tr", {class:cls}, h("th", {scope:"row", text:name}),
        ...[percent(m.count_error), percent(m.size_error), m.ecd_measured == null ? "—" : m.ecd_measured+" / "+m.images, m.no_detection ?? "—", score(m.instance_f1_50), score(m.final_f1), score(m.final_weak_recall)].map(text => h("td", {text})))));
    renderSizes(result, rows, percent);
    const paired = validation.paired_ecd;
    const incomplete = paired && !paired.complete;
    el("ecd-note").classList.toggle("incomplete", !!incomplete);
    el("ecd-note").textContent = paired ? (incomplete ? "전체 직경 개선 판정 보류 · 측정 누락이 있습니다. " : "")
        + "공통 측정 "+paired.common_images+" / "+paired.images+"장 · "+paired.common_dies+" Die · 중앙 직경 오차 "
        +percent(paired.before)+" → "+percent(paired.after) : "공통 측정 이력이 없어 직경 비교를 확인할 수 없습니다.";
    el("verdict").textContent = (result.best_epoch ? "저장한 가중치 · 검증 최적 "+result.best_epoch+" epoch. " : "")
        + (incomplete || !paired ? "공통 측정 범위와 미검출 수를 확인하세요." : verdictText(trained, before || canny));
    const refined = result.pair_refinement && result.pair_refinement !== "none";
    const method = pair ? "R3 DS 영역 쌍 병합("+validation.pair_threshold.toFixed(2)+" 고정)"+(refined ? "과 다중 거리 경계 보정으로" : "으로") : "S5 분할로";
    el("result-note").textContent = method+" 검증 샘플 "+validation.count+"개(Die "+validation.dies+"개)를 채점했습니다. "
        + (trained.size_recall ? "최적 epoch은 검증용 자료에서만 선정했습니다." :
           pair ? "Die별 개수·중앙 직경 오차의 평균이 가장 작은 epoch을 저장했습니다."
            : "검증 데이터에서 임계값을 골랐기 때문에 학습 후 점수가 높게 나올 수 있습니다.")
        + (["public-cu-0.4.32", "public-cu-0.4.33"].includes(result.existing_dataset?.version) ?
           " 공개 구리 패치 "+result.existing_dataset.draws_per_epoch+"개를 매 epoch 훈련에만 추가했습니다." : "")
        + (validation.dies < 2 ? " 검증 Die가 1개뿐이라 점수가 크게 흔들릴 수 있습니다." : "")
        + " 적용 여부는 학습과 검증에 쓰지 않은 최종 평가 Die에서 확인하세요."
        + (result.starting_checkpoint_sha256 ? " 시작 가중치 SHA-256 "+result.starting_checkpoint_sha256 : "");
    const panels = validation.overlay || [];
    el("figure-captions").style.gridTemplateColumns = "repeat("+Math.max(1,panels.length)+",1fr)";
    el("figure-captions").replaceChildren(...panels.map(name => h("span", {text:panelNames[name] ?? "학습 후 모델"})));
    el("result-figure").hidden = true;
    if (!panels.length) return;
    api.getBlob("/api/learning/overlay?id="+encodeURIComponent(job.id)).then(blob => {
        if (shownResult !== id) return;
        image.src = URL.createObjectURL(blob);
        el("result-figure").hidden = false;
    }).catch(() => { if (shownResult === id) el("result-figure").hidden = true; });
}

function showError(box, error) {
    box.textContent = error ? errorText(error) : "";
    box.hidden = !error;
}

async function startTraining(header, files, errorBox) {
    submitting = true; showError(errorBox, null); render();
    if (files.length) header.sizes = files.map(file => file.size);
    try {
        const body = framedBlob(header, files);
        if (body.size > 1024**3) throw Error("한 번에 보낼 수 있는 ZIP 크기는 1 GiB입니다. 큰 자료는 고급 기능의 데이터셋 JSON 경로를 사용하세요.");
        await api.postBytes("/api/learning/start", body);
        submitting = false;
        await refresh();
        go(job.state === "done" ? 5 : 4);
    } catch (error) { showError(errorBox, error); }
    finally { submitting = false; render(); }
}

async function refresh() {
    clearTimeout(timer);
    pollController?.abort();
    const controller = new AbortController();
    pollController = controller;
    const previous = job.state;
    try {
        const status = await api.get("/api/learning/status", {signal:controller.signal});
        if (controller.signal.aborted) return;
        job = status;
        if (!initialized) {
            if (job.example) el("source").add(new Option("합성 예시 데이터셋","example"));
            if (job.state === "running") step = 4;
            initialized = true;
        }
        if (step === 5 && job.state !== "done") { go(reachable(4) ? 4 : 1); return; }
        if (previous === "running" && job.state === "done" && step === 4) { go(5); return; }
    } catch (e) {
        if (!controller.signal.aborted) job = {state:"connecting", public_cu:job.public_cu, legacy_ds:job.legacy_ds, error:errorText(e)};
    } finally {
        if (!controller.signal.aborted) {
            render();
            timer = setTimeout(refresh, job.state === "running" ? 1200 : 3500);
        }
    }
}

function updateAdvancedForm() {
    const source = el("source").value;
    const busy = submitting || job.state === "running";
    const filled = source === "example" || (source === "zip" ? el("zips").files.length > 0 : !!el("dataset").value.trim());
    for (const id of ["source","zips","dataset","epochs","architecture"]) el(id).disabled = busy;
    el("zip-fields").hidden = source !== "zip";
    el("manifest-fields").hidden = source !== "manifest";
    el("example-note").hidden = source !== "example";
    el("start-advanced").textContent = evaluating ? "최종 평가 진행 중…" : checkingEnvironment ? "AI 환경 진단 중…" : "이 자료로 GPU 학습 시작";
    el("start-advanced").disabled = !!trainingIssue("architecture") || evaluating || checkingEnvironment || gpuUnavailable || busy || !filled || job.state === "connecting" || !el("epochs").validity.valid;
}

let imageRequest = 0;
async function refreshImages() {
    const request = ++imageRequest;
    try {
        const view = await api.get("/api/view");
        if (request !== imageRequest) return;
        const pending = view.stage === "results" && !view.results_ready;
        const names = imageNames(view.images || []);
        images = view.stage === "results" && view.results_ready ? (view.images || [])
            .filter(im => im.analysis_state?.state === "done")
            .map(im => ({ ...im, resultVersion: view.result_version, displayName:
                [names.get(im.ref), im.condition_name, im.die_id && "Die " + im.die_id].filter(Boolean).join(" · ") })) : [];
        const select = el("images"), current = select.value;
        select.replaceChildren(...images.map(im => new Option(im.displayName, im.ref)));
        if (images.some(im => im.ref === current)) select.value = current;
        el("label-tools").hidden = !images.length;
        el("label-note").textContent = images.length ? "교정한 경계를 학습 샘플 ZIP으로 저장할 수 있습니다."
            : pending ? "분석 중입니다. 완료 후 목록을 새로 고치세요." : "이 세션에 분석이 완료된 이미지가 없습니다.";
    } catch (e) {
        if (request !== imageRequest) return;
        images = [];
        el("label-tools").hidden = true;
        el("label-note").textContent = errorText(e);
    }
}

for (const button of el("steps").querySelectorAll("button")) button.addEventListener("click", () => go(Number(button.dataset.step)));
for (const button of document.querySelectorAll("[data-go]")) button.addEventListener("click", () => go(Number(button.dataset.go)));
el("mode-real").addEventListener("click", () => chooseStart(false));
el("mode-practice").addEventListener("click", () => chooseStart(true));
el("open-train").addEventListener("click", () => requestOpen("train"));
el("open-tune").addEventListener("click", () => requestOpen("tune"));
el("open-test").addEventListener("click", () => requestOpen("test"));
el("pick-free").addEventListener("click", () => requestOpen("free"));
el("original").addEventListener("change", () => {
    const file = el("original").files[0];
    el("original").value = "";
    if (file && pendingOpen) openImage(pendingOpen, file);
});
el("add-existing").addEventListener("click", () => el("existing-files").click());
el("existing-files").addEventListener("change", async () => {
    const files = [...el("existing-files").files];
    el("existing-files").value = "";
    if (!files.length) return;
    importing = true; render();
    try {
        const restored = [];
        for (const file of files) restored.push(...await readReviewedSamples(file));
        const emptyBefore=!samples.size;
        addSamples(restored);
        if(emptyBefore && files.length===1)storedSet=inventory();
        setPractice(restored.every(sample => sourceOf(sample) === "synthetic"));
        const count = split => restored.filter(sample => sample.split === split).length;
        el("page-status").textContent = "샘플 "+restored.length+"개를 불러왔습니다 · 훈련 "+count("train")+"개 · 검증 "+count("tune")+"개"
            + (count("test") ? " · 최종 평가 "+count("test")+"개(이번 학습에 쓰지 않음)" : "");
        go(!listOf("train").length ? 2 : !listOf("tune").length ? 3 : 4);
    } catch (e) { collectionError(e); }
    finally { importing = false; render(); }
});
el("w-epochs").addEventListener("input", render);
el("start").addEventListener("click", () => {
    if (el("start").disabled || !ready()) return;
    startTraining({source:"zip", epochs:Number(el("w-epochs").value), ...modelRequest("w-model")},
        [...listOf("train"), ...listOf("tune")].map(sample => sample.file), el("error"));
});
el("training-form").addEventListener("input", updateAdvancedForm);
el("training-form").addEventListener("submit", async event => {
    event.preventDefault();
    if (checkingEnvironment || el("start-advanced").disabled) return;
    const source = el("source").value;
    const header = {source, epochs:Number(el("epochs").value), ...modelRequest("architecture")};
    if (source === "manifest") header.path = el("dataset").value.trim().replace(/^"(.*)"$/, "$1");
    const files = source === "zip" ? [...el("zips").files] : [];
    submitting = true;
    render();
    try {
        if (files.length) {
            const items = [];
            for (const file of files) items.push(...await readReviewedSamples(file));
            validateSamples(items);
            if (!["train","tune"].every(split => items.some(s => s.split === split))) throw Error("훈련과 검증 샘플이 모두 필요합니다.");
        }
        await startTraining(header, files, el("advanced-error"));
    } catch (error) { showError(el("advanced-error"), error); }
    finally { submitting = false; render(); }
});
el("model").addEventListener("click", async () => {
    if (savingModel || job.state!=="done" || !job.id) return;
    const id=job.id, name="Cu-grain-"+id+".pt";
    const status=el("model-status");
    savingModel=true;
    el("model").disabled=true;
    status.textContent="학습 모델을 준비하고 있습니다.";
    try {
        await api.download("/api/learning/model?id="+encodeURIComponent(id),name);
        if(shownResult===id)status.textContent=name+" 다운로드를 요청했습니다. 파일이 저장됐는지 확인하세요.";
    } catch (error) { if(shownResult===id)status.textContent=errorText(error); }
    finally { savingModel=false; el("model").disabled=job.state!=="done" || !job.result; }
});
el("bundle-saved").addEventListener("click",()=>{
    if(!sameSet(requestedSet))return;
    storedSet=requestedSet;
    requestedSet=null;
    el("result-status").textContent="현재 데이터셋의 ZIP을 확인했습니다.";
    render();
});
el("bundle").addEventListener("click", async () => {
    if (!samples.size || importing || exporting) return;
    const setToSave=inventory();
    const parts = [];
    for (const {file} of samples.values()) {
        const size = new DataView(new ArrayBuffer(4));
        size.setUint32(0, file.size, true);
        parts.push(size.buffer, file);
    }
    exporting = true; render();
    try {
        const body = new Blob(parts);
        if (body.size > 1024**3) throw Error("1 GiB 이하로 샘플을 나눠 저장하세요.");
        const res = await api.raw("/api/annotation/dataset", {method:"POST", body});
        saveBlob(await res.blob(), "cu-grain-dataset.zip");
        requestedSet=setToSave;
        el("result-status").textContent = "샘플 "+samples.size+"개를 묶어 ZIP 다운로드를 요청했습니다. 파일이 저장됐는지 확인하세요.";
    } catch (e) { el("result-status").textContent = errorText(e); }
    finally { exporting = false; render(); }
});
el("edit").addEventListener("click", () => {
    const im = images.find(item => item.ref === el("images").value);
    if (im) openGrainEditor(api, im, collectSample, {
        conflict:editorConflict, resultVersion:im.resultVersion, displayName:im.displayName
    });
});
el("refresh-images").addEventListener("click", refreshImages);
window.addEventListener("focus", refreshImages);
for (const id of ["w-model", "architecture"]) el(id).addEventListener("change", () => { el(id).dataset.chosen = "1"; render(); });
el("w-model-public").addEventListener("change",render);
window.addEventListener("focus", refreshCheckpoints);
window.addEventListener("pagehide", () => { clearTimeout(timer); pollController?.abort(); });
window.addEventListener("pageshow", event => { if (event.persisted) refresh(); });
evaluation = mountEvaluation(api, () => ({
    samples:[...samples.values()], files:checkpointKeys, job, checking:checkingEnvironment, gpuUnavailable, submitting, importing
}), busy => {
    evaluating = busy;
    renderJob();
    updateAdvancedForm();
});
mountDiagnostics(api, (busy, unavailable) => {
    gpuUnavailable = unavailable;
    checkingEnvironment = busy;
    evaluation.update();
    renderJob();
    updateAdvancedForm();
});
refreshImages();
refreshCheckpoints();
render();
refresh();

