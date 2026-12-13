"""Combine the editor's reviewed sample archives into a portable indexed dataset."""
import json
from pathlib import Path
import shutil
import sys
import zipfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
from grain_splits import SampleRegistry

def bundle(work):
    registry = SampleRegistry()
    entries, sources, ids, dies, originals = [], set(), set(), {}, {}
    required = {"image.pgm","roi.pgm","labels.u32","sample.json","manifest-entry.json"}
    allowed = required | {"weak.pgm","uncertain.pgm","voids.pgm"}
    with zipfile.ZipFile(work/"dataset.zip","x") as output:
        for path in sorted(work.glob("input-*.zip")):
            with zipfile.ZipFile(path) as archive:
                members = {}
                roots = set()
                for item in archive.infolist():
                    parts = item.filename.split("/")
                    if len(parts)!=2 or parts[1] not in allowed or parts[1] in members or item.compress_type != zipfile.ZIP_STORED:
                        raise ValueError("라벨 편집기에서 저장한 샘플 ZIP을 사용하세요.")
                    roots.add(parts[0])
                    members[parts[1]] = item
                if not required <= members.keys() or len(roots)!=1:
                    raise ValueError("샘플에 ROI, 라벨 또는 검토 정보가 없습니다.")
                def read_meta(name):
                    if members[name].file_size > 65536:
                        raise ValueError("샘플 메타데이터가 너무 큽니다.")
                    return json.loads(archive.read(members[name]))
                row, meta = read_meta("manifest-entry.json"),read_meta("sample.json")
                registry.add(row, meta)
                sid, split = row["id"], row["split"]
                if (not sid or sid in ids or roots != {sid} or not all(c.isascii() and (c.isalnum() or c in "-_") for c in sid)
                        or split not in {"train","tune","test"} or meta.get("reviewed") is not True
                        or meta["source"] not in {"real","synthetic"} or not row["die"] or row["original"] != meta["original_sha256"]):
                    raise ValueError("중복 샘플 또는 잘못된 검토 정보입니다.")
                if dies.setdefault(row["die"],(split,row.get("condition"))) != (split,row.get("condition")) or originals.setdefault(row["original"],split)!=split:
                    raise ValueError("같은 die와 원본은 같은 자료 용도로 지정하세요.")
                ids.add(sid)
                sources.add(meta["source"])
                if len(sources)>1:
                    raise ValueError("실측과 합성 샘플은 각각 별도 데이터셋으로 저장하세요.")
                row["dir"] = sid
                entries.append(row)
                for name,item in members.items():
                    with archive.open(item) as src, output.open(sid+"/"+name,"w") as dst:
                        shutil.copyfileobj(src,dst)
        if not entries:
            raise ValueError("검토한 샘플을 먼저 추가하세요.")
        output.writestr("manifest.json",json.dumps({"source":sources.pop(),"samples":entries},ensure_ascii=False,indent=2))

if __name__=="__main__":
    bundle(Path(sys.argv[1]))
