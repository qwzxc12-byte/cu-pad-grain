// Editor and dataset archives store entries without compression. Keep image bytes in Blob slices.
const invalid = () => Error("편집기에서 저장한 샘플 또는 데이터셋 ZIP을 확인하세요.");
const normal = value => String(value ?? "").normalize("NFKC").trim().toLowerCase();
const names = {train:"훈련", tune:"검증", test:"최종 평가"};

export function conflict(items, sample) {
    for (const row of items) {
        const other = names[row.split];
        if (sample.source !== row.source) return "연습 영상과 실측 원본은 별도 데이터셋으로 관리하세요.";
        if (row.key === sample.key) return other+"에 동일한 원본 범위가 있습니다. 교체하려면 기존 샘플을 먼저 목록에서 빼세요.";
        if (sample.id && normal(sample.id) === normal(row.id)) return other+"에 같은 ID의 샘플이 이미 있습니다.";
        const sameDie = normal(sample.die) && normal(row.die) === normal(sample.die);
        if (row.split !== sample.split) {
            if (sameDie) return "Die "+row.die+" · 이미 "+other+"에 있습니다. 같은 Die는 한 용도로만 지정하세요.";
            if (row.pixels && row.pixels===sample.pixels) return "이미 "+other+"에 사용한 영상과 픽셀이 동일합니다.";
            if (normal(row.original) === normal(sample.original)) return "이미 "+other+"에 사용한 원본입니다. 다른 원본을 선택하세요.";
        }
        if (sameDie && row.condition != null && sample.condition != null && row.condition !== sample.condition)
            return "같은 Die의 공정 조건을 일치시키세요.";
    }
    return "";
}

export function validateSamples(samples) {
    const checked = [];
    for (const sample of samples) {
        const issue = conflict(checked, sample);
        if (issue) throw Error(sample.name+" · "+issue);
        checked.push(sample);
    }
    if (checked.length > 500) throw Error("한 번에 최대 500개 샘플을 관리할 수 있습니다.");
}

// Rebuild just the central directory offsets when taking one original sample out of a dataset.
function singleZip(entries) {
    const parts = [], index = [];
    let offset = 0, size = 0;
    for (const {bytes, header} of entries) {
        header.setUint32(42, offset, true);
        parts.push(bytes);
        index.push(header);
        offset += bytes.size;
        size += header.byteLength;
    }
    const end = new DataView(new ArrayBuffer(22));
    end.setUint32(0, 0x06054b50, true);
    for (const pos of [8,10]) end.setUint16(pos, entries.length, true);
    end.setUint32(12, size, true);
    end.setUint32(16, offset, true);
    return new Blob([...parts, ...index, end], {type:"application/zip"});
}

export async function readReviewedSamples(file) {
    if (file.size < 22 || file.size > 1024**3) throw invalid();
    const end = new DataView(await file.slice(-22).arrayBuffer());
    if (end.getUint32(0,true) !== 0x06054b50) throw invalid();
    const count = end.getUint16(10,true), start = end.getUint32(16,true);
    if (count > 4001 || start + end.getUint32(12,true) !== file.size-22 || file.size-start > 4*1024**2) throw invalid();
    const dir = await file.slice(start,-22).arrayBuffer();
    const folders = new Map();
    let manifest, offset = 0;
    for (let i=0; i<count; i++) {
        const h = new DataView(dir, offset);
        if (h.getUint32(0,true) !== 0x02014b50 || h.getUint16(10,true) || (h.getUint16(8,true)&9)) throw invalid();
        const length = h.getUint16(28,true);
        const next = offset+46+length+h.getUint16(30,true)+h.getUint16(32,true);
        const path = new TextDecoder().decode(new Uint8Array(dir,offset+46,length));
        const pos = h.getUint32(42,true), size = h.getUint32(20,true);
        const local = new DataView(await file.slice(pos,pos+30).arrayBuffer());
        if (local.getUint32(0,true)!==0x04034b50 || local.getUint32(18,true)!==size) throw invalid();
        const data = pos+30+local.getUint16(26,true)+local.getUint16(28,true);
        if (data+size>start || next>dir.byteLength) throw invalid();
        const header = new DataView(dir.slice(offset,next));
        offset = next;
        if (path === "manifest.json") {
            if (manifest || size>1024**2) throw invalid();
            manifest = JSON.parse(await file.slice(data,data+size).text());
            continue;
        }
        const [id,name,...extra] = path.split("/");
        if (!id || !name || extra.length) throw invalid();
        if (!folders.has(id)) folders.set(id,{entries:[], fields:new Map()});
        const group = folders.get(id);
        if (group.fields.has(name)) throw invalid();
        group.entries.push({bytes:file.slice(pos,data+size),header});
        let value = true;
        if (name.endsWith(".json")) {
            if (size>65536) throw invalid();
            value = JSON.parse(await file.slice(data,data+size).text());
        }
        group.fields.set(name,value);
    }
    if (!folders.size || folders.size>500 || (manifest ? manifest.samples?.length!==folders.size : folders.size!==1)) throw invalid();
    const samples = [];
    for (const [id,{entries,fields}] of folders) {
        const meta = fields.get("sample.json"), row = fields.get("manifest-entry.json");
        if (!["labels.u32","roi.pgm","image.pgm"].every(k=>fields.has(k)) || meta?.reviewed!==true ||
            !row?.original || !normal(row.die) || row.id!==id || meta.original_sha256!==row.original ||
            !["synthetic","real"].includes(meta.source) || !Object.hasOwn(names,row.split) ||
            !Array.isArray(meta.crop_xywh) || meta.crop_xywh.length!==4 ||
            !meta.crop_xywh.every((v,i)=>Number.isInteger(v) && v>=(i<2?0:1))) throw invalid();
        if (manifest) {
            const item = manifest.samples.find(x=>x.dir===id);
            if (manifest.source!==meta.source || !item || ["id","original","die","split","condition","group"].some(k=>item[k]!==row[k])) throw invalid();
        }
        if (row.split==="test" && (meta.agent_assisted || meta.cnn_preview_seen || meta.cnn_applied ||
            !(meta.label_origin==="human_manual" || (meta.source==="synthetic" && meta.label_origin==="synthetic_truth"))))
            throw Error("최종 평가는 모델 초안 없이 직접 그린 검수 라벨만 사용할 수 있습니다.");
        const [,,w,h] = meta.crop_xywh;
        samples.push({key:[normal(row.original),...meta.crop_xywh].join("/"), id, condition:row.condition, pixels:meta.image_pixels_sha256,
            file:manifest ? singleZip(entries) : file, name:meta.file_name, die:row.die.trim(),
            split:row.split, area:w+" × "+h, original:row.original, source:meta.source, noBoundary:meta.boundary_pixels===0});
    }
    return samples;
}
