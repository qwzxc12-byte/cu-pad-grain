import { framedBlob } from "./grain-edits.js";

const JOB = "cu-grain-job/v1";
const PROPOSAL = "cu-grain-proposal/v1";
const maxPixels = 64000000;
const invalid = text => { throw Error(text); };
const sha = async bytes => Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256", bytes)),
    n => n.toString(16).padStart(2,"0")).join("");
const hex = s => typeof s === "string" && /^[a-f0-9]{64}$/.test(s);

function target(model, b, digest) {
    return {original_sha256:model.meta.original_sha256, revision:model.meta.revision,
        crop_xywh:[b.x,b.y,b.w,b.h], base_sha256:digest};
}
function checkTarget(t) {
    if (!t || !hex(t.original_sha256) || !hex(t.revision) || !hex(t.base_sha256)
        || !Array.isArray(t.crop_xywh) || t.crop_xywh.length !== 4
        || !t.crop_xywh.every(v => Number.isSafeInteger(v) && v >= 0 && v <= 0xffffffff)) {
        invalid("작업 파일의 영상 식별자 또는 좌표를 읽을 수 없습니다.");
    }
    const [x,y,w,h] = t.crop_xywh;
    if (!w || !h || w*h > maxPixels) invalid("작업 범위 크기가 올바르지 않습니다.");
    return {x,y,w,h};
}
function sameSource(model, bounds, t) {
    const crop = [bounds.x,bounds.y,bounds.w,bounds.h];
    if (t.original_sha256 !== model.meta.original_sha256 || t.revision !== model.meta.revision
        || !crop.every((v,i) => v === t.crop_xywh[i])) {
        invalid("영상, 분석 설정 또는 검토 범위가 다릅니다. 해당 작업 파일을 같은 분석 결과에서 여세요.");
    }
}
function payload(model) {
    return new Blob([model.gray, model.labelBytes(), model.flags]).arrayBuffer();
}
export async function createJob(model, bounds, assisted) {
    const bytes = await payload(model);
    const header = {schema:JOB, target:target(model,bounds,await sha(bytes)), agent_assisted:assisted,
        cnn_seen:model.cnnSeen,cnn_applied:model.cnnApplied};
    return framedBlob(header,[bytes]);
}
export async function readJob(file) {
    if (file.size < 4 || file.size > 4+8192+6*maxPixels) invalid("작업 파일 크기가 올바르지 않습니다.");
    const size = new DataView(await file.slice(0,4).arrayBuffer()).getUint32(0,true);
    if (!size || size > 8192 || file.size < 4+size) invalid("작업 파일 머리말을 읽을 수 없습니다.");
    const header = JSON.parse(await file.slice(4,4+size).text());
    if (header.schema !== JOB || typeof header.agent_assisted !== "boolean") invalid("지원하지 않는 경계 작업 파일입니다.");
    const bounds = checkTarget(header.target);
    if (file.size !== 4+size+6*bounds.w*bounds.h) invalid("작업 파일의 픽셀 수가 맞지 않습니다.");
    const bytes = await file.slice(4+size).arrayBuffer();
    if (await sha(bytes) !== header.target.base_sha256) invalid("작업 파일 내용이 바뀌었습니다.");
    return {header,bounds,bytes};
}
export function restoreJob(model, job) {
    sameSource(model,job.bounds,job.header.target);
    const n = model.ids.length;
    const gray = new Uint8Array(job.bytes,0,n), labels = new DataView(job.bytes,n,n*4);
    const flags = new Uint8Array(job.bytes,5*n,n);
    let max = 0;
    for (let i=0; i<n; i++) {
        const id = labels.getUint32(i*4,true);
        if (gray[i] !== model.gray[i] || (!model.meta.manual && (id === 0) !== (model.ids[i] === 0)) || id > n
            || flags[i] > 2 || (!id && flags[i])) invalid("작업 파일이 현재 Cu 원본 픽셀 또는 ROI와 맞지 않습니다.");
        model.ids[i] = id;
        max = Math.max(max,id);
    }
    model.nextId = max+1;
    model.flags.set(flags);
    model.cnnSeen = job.header.cnn_seen === true || job.header.cnn_applied === true;
    model.cnnApplied = job.header.cnn_applied === true;
}

function applyOperation(model, op) {
    const point = p => {
        if (!Array.isArray(p) || p.length !== 2 || !p.every(Number.isSafeInteger)
            || p[0]<0 || p[0]>=model.w || p[1]<0 || p[1]>=model.h) invalid("범위 밖 좌표입니다.");
        return p[1]*model.w+p[0];
    };
    if (!op || typeof op !== "object") invalid("교정 동작의 형식을 확인하세요.");
    if (op.op === "merge") return model.merge(model.ids[point(op.a)], model.ids[point(op.b)]);
    const path = op.points;
    if (!Array.isArray(path) || !path.length || path.length > 2048) invalid("선의 좌표 개수가 올바르지 않습니다.");
    path.forEach(point);
    if (op.op === "split") {
        if (path.length < 2) invalid("경계선에는 두 점 이상이 필요합니다.");
        return model.split(point(op.seed),path);
    }
    const flag = {uncertain:1,weak:2,erase:0};
    if (!Object.hasOwn(flag,op.op) || !Number.isInteger(op.radius) || op.radius<1 || op.radius>24) {
        invalid("표시 종류 또는 붓 반경이 올바르지 않습니다.");
    }
    return model.brush(path,op.radius,flag[op.op]);
}
export async function previewProposal(file, model, bounds) {
    if (file.size > 1024*1024) invalid("교정안은 1 MiB까지 불러올 수 있습니다.");
    const doc = JSON.parse(await file.text());
    if (doc.schema !== PROPOSAL) invalid("지원하지 않는 에이전트 교정안입니다.");
    checkTarget(doc.target);
    sameSource(model,bounds,doc.target);
    if (await sha(await payload(model)) !== doc.target.base_sha256) {
        invalid("작업을 내보낸 뒤 라벨이 달라졌습니다. 해당 작업 파일을 다시 열거나 최신 라벨로 교정안을 만드세요.");
    }
    if (!Array.isArray(doc.operations) || !doc.operations.length || doc.operations.length>64) invalid("교정안은 1~64개 동작을 담아야 합니다.");
    // Stage edits privately. A rejected operation must leave both the manual labels and undo history intact.
    const draft = model.copyForPreview();
    let changed = 0;
    for (const [i,op] of doc.operations.entries()) {
        try {
            if (applyOperation(draft,op)) changed++;
            draft.history.length = 0;
            draft.historyBytes = 0;
        } catch(e) { throw Error((i+1)+"번째 동작을 반영할 수 없습니다. "+e.message); }
        await new Promise(resolve => setTimeout(resolve,0));
    }
    if (!changed) invalid("현재 라벨과 다른 픽셀이 없습니다.");
    return {draft,changed};
}
