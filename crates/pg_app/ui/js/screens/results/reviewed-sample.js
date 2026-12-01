// Read metadata without decompressing the native pixel maps in a stored editor ZIP.
export async function readReviewedSample(file) {
    const invalid = () => Error("편집기에서 저장한 검토 샘플 ZIP을 선택하세요.");
    const json = {};
    let offset=0, count=0;
    while (offset+30<=file.size && ++count<=16) {
        const h = new DataView(await file.slice(offset,offset+30).arrayBuffer());
        if (h.getUint32(0,true)!==0x04034b50) break;
        if (h.getUint16(8,true)!==0 || h.getUint16(6,true)&8) throw invalid();
        const size=h.getUint32(18,true), nameLen=h.getUint16(26,true), extra=h.getUint16(28,true);
        const name=await file.slice(offset+30,offset+30+nameLen).text();
        const start=offset+30+nameLen+extra;
        if (start+size>file.size) throw invalid();
        const field=name.split("/").pop();
        if (["manifest-entry.json","sample.json"].includes(field)) {
            if (size>65536 || json[field]) throw invalid();
            json[field]=JSON.parse(await file.slice(start,start+size).text());
        }
        offset=start+size;
    }
    const meta=json["sample.json"], row=json["manifest-entry.json"];
    if (!meta?.reviewed || !row?.original || meta.original_sha256!==row.original
        || !Array.isArray(meta.crop_xywh) || meta.crop_xywh.length!==4
        || !["train","tune","test"].includes(row.split)) throw invalid();
    const [,,w,h]=meta.crop_xywh;
    return {key:[row.original,...meta.crop_xywh].join("/"),file,name:meta.file_name,die:row.die,split:row.split,area:w+" × "+h,
        original:row.original,source:meta.source};
}
