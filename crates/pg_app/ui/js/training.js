import { createApi, readToken, errorText, saveBlob } from "./lib/api.js";
import { h } from "./lib/dom.js";
import { framedBlob } from "./screens/results/grain-edits.js";
import { openGrainEditor } from "./screens/results/grain-editor.js";
import { readReviewedSample } from "./screens/results/reviewed-sample.js";

const api = createApi({token:readToken()});
const el = id => document.getElementById(id);
const splitNames = {train:"훈련", tune:"검증", test:"최종 평가"};
const otherSplit = {train:"tune", tune:"train"};
const panelNames = {truth:"검증 라벨", "canny-40":"Canny 40", before:"학습 전 모델"};
const samples = new Map();
const openers = [el("open-train"), el("open-tune"), el("pick-free")];
let practice = null;
let step = 1;
let job = {state:"connecting"};
let initialized = false;
let submitting = false;
let pendingOpen = "";
let shownResult = "";
let images = [];
let timer;
let pollController;
let loadedCatalog = false;

function modelRequest(id) {
    const value = el(id).value;
    return value.startsWith("checkpoint:") ? {model:"ds-unet", checkpoint:value.slice(11)} : {model:value};
}

async function refreshCheckpoints() {
    try {
        const {files} = await api.get("/api/learning/checkpoints");
        for (const id of ["w-model", "architecture"]) {
            const select = el(id);
            const previous = select.value;
            const recommended = files.includes("r3-ds384.pt") ? "checkpoint:r3-ds384.pt" : previous;
            const options = [...select.options].filter(option => !option.value.startsWith("checkpoint:"));
            for (const key of files) {
                const name = key === "r3-ds384.pt" ? "R3 DS 384 · 배포 기준" :
                    key === "r3-convnext384.pt" ? "R3 ConvNeXt 384 · 비교용" : key.replace(/^local\/[a-f0-9]{64}--/, "내 모델 · ");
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
        el("checkpoint-status").textContent = files.includes("r3-ds384.pt") ? "" : "R3 가중치는 배포 ZIP의 cu-ds-model 폴더에서 읽습니다.";
    } catch (error) {
        el("checkpoint-status").textContent = "가중치 목록을 읽지 못했습니다. "+errorText(error);
    }
    render();
}

const listOf = split => [...samples.values()].filter(sample => sample.split === split);
const diesOf = list => new Set(list.map(sample => sample.die));
const sourceOf = sample => sample.source === "synthetic" ? "synthetic" : "real";
const trainingKinds = () => new Set([...samples.values()].filter(s => s.split !== "test").map(sourceOf));

function checks() {
    const train = listOf("train"), tune = listOf("tune");
    const shared = [...diesOf(train)].filter(die => diesOf(tune).has(die));
    const sameOriginal = train.some(a => tune.some(b => a.original === b.original));
    return [
        [train.length > 0, "훈련 데이터 "+train.length+"개 · Die "+diesOf(train).size+"개", "2단계에서 훈련 데이터를 1개 이상 저장하세요."],
        [tune.length > 0, "검증 데이터 "+tune.length+"개 · Die "+diesOf(tune).size+"개", "3단계에서 검증 데이터를 1개 이상 저장하세요."],
        [!shared.length && !sameOriginal, "훈련과 검증의 Die·원본이 겹치지 않습니다.", shared.length
            ? "Die "+shared.join(", ")+"가 훈련과 검증에 모두 있습니다. 한쪽 목록에서 빼세요."
            : "같은 원본 영상이 훈련과 검증에 모두 있습니다. 한쪽 목록에서 빼세요."],
        [new Set([...train, ...tune].map(sourceOf)).size <= 1, "한 종류의 영상만 사용합니다.",
            "연습 영상과 회사 원본이 섞여 있습니다. 한 종류만 남기세요."],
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
    for (const id of ["open-train","open-tune"]) el(id).textContent = value ? "연습 영상 열고 그리기" : "원본 열고 그리기";
}

function chooseStart(isPractice) {
    const others = [...samples.values()].filter(s => s.split !== "test" && (sourceOf(s) === "synthetic") !== isPractice);
    if (others.length) {
        if (!window.confirm((isPractice ? "회사 원본" : "연습 영상")+" 샘플 "+others.length+"개를 목록에서 빼고 시작할까요?")) return;
        for (const sample of others) samples.delete(sample.key);
    }
    setPractice(isPractice);
    go(2);
}

function collectSample(sample) {
    samples.set(sample.key, sample);
    render();
}

function editorConflict(split) {
    const other = otherSplit[split], name = splitNames[other];
    return ({die, original, source}) => {
        if (die && listOf(other).some(s => s.die === die)) return "Die "+die+"는 "+name+" 데이터에 이미 있으니 다른 Die ID 입력";
        if (listOf(other).some(s => s.original === original)) return "이 원본은 "+name+" 데이터에 이미 썼으니 다른 원본 사용";
        const kinds = trainingKinds();
        if (kinds.size && !kinds.has(source)) return "연습 영상과 회사 원본은 함께 학습할 수 없음";
        return "";
    };
}

function openingProblem(split, im) {
    const other = otherSplit[split];
    if (listOf(other).some(s => s.original === im.ref.replace(/^raw-/, ""))) {
        return "이 원본은 "+splitNames[other]+" 데이터에 이미 썼습니다. 다른 원본을 여세요.";
    }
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
            : await api.post("/api/annotation/example", {index:kind === "tune" ? 1 : 0});
        const problem = kind === "free" ? "" : openingProblem(kind, im);
        if (problem) { status.textContent = problem; return; }
        const options = kind === "free" ? {} : {split:kind, assist:kind === "train", conflict:editorConflict(kind),
            die:practice ? (kind === "train" ? "연습-D1" : "연습-D2") : ""};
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
        h("span", {text:item.name+" · "+item.area+" px · Die "+item.die}),
        h("button", {type:"button", class:"ui-btn ui-btn--quiet", text:"목록에서 빼기",
            "aria-label":item.name+" "+item.area+" 목록에서 빼기",
            on:{click:() => { samples.delete(item.key); render(); }}}))));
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
    el("next-2").disabled = !listOf("train").length;
    el("why-2").textContent = listOf("train").length ? "" : "훈련 데이터를 1개 이상 저장하면 다음으로 갈 수 있습니다.";
    el("next-3").disabled = !reachable(4);
    el("why-3").textContent = reachable(4) ? "" : "검증 데이터를 1개 이상 저장하면 다음으로 갈 수 있습니다.";
    const tests = listOf("test").length;
    el("checks").replaceChildren(...checks().map(([ok, good, fix]) => h("li", {class:ok ? "" : "is-bad", text:ok ? good : fix})),
        ...(tests ? [h("li", {class:"is-info", text:"최종 평가용 "+tests+"개는 이번 학습에 쓰지 않습니다."})] : []));
    el("bundle").disabled = !samples.size;
    renderJob();
    renderResult();
    updateAdvancedForm();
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
    el("start").disabled = submitting || running || !ready() || job.state === "connecting" || !el("w-epochs").validity.valid || el("w-model").selectedOptions[0]?.disabled;
    el("start").textContent = running ? "학습 진행 중…" : "GPU 학습 시작";
    el("start-why").textContent = job.state === "connecting" ? (job.error || "서버에 연결하는 중입니다.")
        : !ready() && !running ? "위의 빠진 항목을 채우면 시작할 수 있습니다."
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

function renderResult() {
    const result = job.state === "done" ? job.result : null;
    el("directory").textContent = job.dir || "";
    el("model").disabled = !result;
    const id = result ? job.id : "";
    if (shownResult === id) return;
    shownResult = id;
    const image = el("result-image");
    if (image.hasAttribute("src")) {
        URL.revokeObjectURL(image.src);
        image.removeAttribute("src");
    }
    el("result-figure").hidden = true;
    if (!result) return;
    const validation = result.validation;
    el("result-table").hidden = el("result-figure").hidden = !validation;
    if (!validation) {
        el("verdict").textContent = "검증 데이터 없이 학습했습니다. 점수를 보려면 3단계에서 검증 데이터를 만들고 다시 학습하세요.";
        el("result-note").textContent = "";
        return;
    }
    const {canny, before, trained} = validation.methods;
    const cutoff = value => Number.isFinite(value) ? " · 임계값 "+value.toFixed(2) : "";
    const percent = value => Number.isFinite(value) ? (100*value).toFixed(1)+"%" : "—";
    const startName = result.checkpoint || result.architecture;
    const rows = [["Canny 40", canny, ""], ["학습 전 "+startName+cutoff(validation.before_threshold), before, ""],
        ["학습 후 "+result.architecture+cutoff(validation.threshold), trained, "is-trained"]].filter(row => row[1]);
    el("result-rows").replaceChildren(...rows.map(([name, m, cls]) => h("tr", {class:cls}, h("th", {scope:"row", text:name}),
        ...[percent(m.count_error), percent(m.size_error), score(m.instance_f1_50), score(m.final_f1), score(m.final_weak_recall)].map(text => h("td", {text})))));
    el("verdict").textContent = (result.best_epoch ? "저장한 가중치 · 검증 최적 "+result.best_epoch+" epoch. " : "")
        + verdictText(trained, before || canny);
    el("result-note").textContent = "S5 분할로 검증 샘플 "+validation.count+"개(Die "+validation.dies+"개)를 채점했습니다. "
        + "학습 후 모델의 임계값을 이 검증 데이터로 골랐기 때문에 학습 후 점수는 실제보다 조금 높게 나올 수 있습니다."
        + (validation.dies < 2 ? " 검증 Die가 1개뿐이라 점수가 크게 흔들릴 수 있습니다." : "")
        + " 회사 적용 여부는 최종 평가 Die에서 배포 폴더의 R3-회사학습.md에 따라 점검하세요."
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
        go(4);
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
        if (previous === "running" && job.state === "done" && step === 4) { go(5); return; }
    } catch (e) {
        if (!controller.signal.aborted) job = {state:"connecting", error:errorText(e)};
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
    el("start-advanced").disabled = busy || !filled || job.state === "connecting" || !el("epochs").validity.valid || el("architecture").selectedOptions[0]?.disabled;
}

async function refreshImages() {
    try {
        const view = await api.get("/api/view");
        images = view.stage === "results" ? (view.images || []).filter(im => im.analysis_state?.state === "done") : [];
        const select = el("images"), current = select.value;
        select.replaceChildren(...images.map(im => new Option(im.file_name, im.ref)));
        if (images.some(im => im.ref === current)) select.value = current;
        el("label-tools").hidden = !images.length;
        el("label-note").textContent = images.length ? "교정한 경계를 학습 샘플 ZIP으로 저장할 수 있습니다."
            : "이 세션에 분석이 완료된 이미지가 없습니다.";
    } catch (e) { el("label-note").textContent = errorText(e); }
}

for (const button of el("steps").querySelectorAll("button")) button.addEventListener("click", () => go(Number(button.dataset.step)));
for (const button of document.querySelectorAll("[data-go]")) button.addEventListener("click", () => go(Number(button.dataset.go)));
el("mode-real").addEventListener("click", () => chooseStart(false));
el("mode-practice").addEventListener("click", () => chooseStart(true));
el("open-train").addEventListener("click", () => requestOpen("train"));
el("open-tune").addEventListener("click", () => requestOpen("tune"));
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
    try {
        const restored = [];
        for (const file of files) restored.push(await readReviewedSample(file));
        for (const sample of restored) samples.set(sample.key, sample);
        if (practice === null) setPractice(restored.every(sample => sourceOf(sample) === "synthetic"));
        const count = split => restored.filter(sample => sample.split === split).length;
        el("page-status").textContent = "샘플 "+restored.length+"개를 불러왔습니다 · 훈련 "+count("train")+"개 · 검증 "+count("tune")+"개"
            + (count("test") ? " · 최종 평가 "+count("test")+"개(이번 학습에 쓰지 않음)" : "");
        go(!listOf("train").length ? 2 : !listOf("tune").length ? 3 : 4);
    } catch (e) { el("page-status").textContent = errorText(e); }
});
el("w-epochs").addEventListener("input", render);
el("start").addEventListener("click", () => {
    if (el("start").disabled) return;
    startTraining({source:"zip", epochs:Number(el("w-epochs").value), ...modelRequest("w-model")},
        [...listOf("train"), ...listOf("tune")].map(sample => sample.file), el("error"));
});
el("training-form").addEventListener("input", updateAdvancedForm);
el("training-form").addEventListener("submit", event => {
    event.preventDefault();
    if (el("start-advanced").disabled) return;
    const source = el("source").value;
    const header = {source, epochs:Number(el("epochs").value), ...modelRequest("architecture")};
    if (source === "manifest") header.path = el("dataset").value.trim().replace(/^"(.*)"$/, "$1");
    startTraining(header, source === "zip" ? [...el("zips").files] : [], el("advanced-error"));
});
el("model").addEventListener("click", async () => {
    try { await api.download("/api/learning/model?id="+encodeURIComponent(job.id), "unet.pt"); }
    catch (error) { el("result-status").textContent = errorText(error); }
});
el("bundle").addEventListener("click", async () => {
    const parts = [];
    for (const {file} of samples.values()) {
        const size = new DataView(new ArrayBuffer(4));
        size.setUint32(0, file.size, true);
        parts.push(size.buffer, file);
    }
    el("bundle").disabled = true;
    try {
        const body = new Blob(parts);
        if (body.size > 1024**3) throw Error("1 GiB 이하로 샘플을 나눠 저장하세요.");
        const res = await api.raw("/api/annotation/dataset", {method:"POST", body});
        saveBlob(await res.blob(), "cu-grain-dataset.zip");
        el("result-status").textContent = "데이터셋 ZIP에 manifest.json과 샘플 "+samples.size+"개를 저장했습니다.";
    } catch (e) { el("result-status").textContent = errorText(e); }
    finally { el("bundle").disabled = !samples.size; }
});
el("edit").addEventListener("click", () => {
    const im = images.find(item => item.ref === el("images").value);
    if (im) openGrainEditor(api, im, collectSample);
});
window.addEventListener("focus", refreshImages);
for (const id of ["w-model", "architecture"]) el(id).addEventListener("change", () => { el(id).dataset.chosen = "1"; render(); });
window.addEventListener("focus", refreshCheckpoints);
window.addEventListener("pagehide", () => { clearTimeout(timer); pollController?.abort(); });
window.addEventListener("pageshow", event => { if (event.persisted) refresh(); });
refreshImages();
refreshCheckpoints();
render();
refresh();

