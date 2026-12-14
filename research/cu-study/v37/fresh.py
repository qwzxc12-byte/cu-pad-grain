"""Generate the third group in a private local folder only after the model list is sealed."""
from pathlib import Path
import sys,os
os.environ["CUDA_VISIBLE_DEVICES"]="-1"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37.registry import *
from evaluate_cu33 import RUNNER,BASE
from grain_nn import run_rust,read_gray
from benchmark_small_grains import SampleRegistry,synthetic_row,scenario,FIELDS
from collections import Counter
from bench import SIM_START
from zipfile import ZipFile

STAMP=D/"generated.json"


def main():
    plan,token=locked()
    verify(RUNNER)
    verify(BASE/"benchmark.zip")
    if STAMP.is_file():
        source=get(STAMP)
        assert source["token"]==token
        checked(source["inputs"])
        print("Already generated",token)
        return
    assert plan["fresh"]==[3761000,3761107]
    destination=D/"fresh"
    if not (destination/"manifest.json").exists():
        print("Locked model list",token,now(),flush=True)
        run_rust(RUNNER,"synthetic-test",destination,"3761000","108")
    registry=SampleRegistry()
    real=BASE/"expanded"
    train=get(real/"manifest.json")["samples"]
    assert Counter(z["split"]for z in train)=={"train":720,"tune":18}
    raw_hashes={}
    label_hashes={}
    def add(r,m,tag,image,mask):
        registry.add(r,m)
        for seen,h in [(raw_hashes,image),(label_hashes,mask)]:
            if h in seen:raise ValueError("Repeated full field or ID raster "+str([seen[h],r["id"]]))
            seen[h]=[tag,r["id"]]
    for item in train:
        p=real/item["dir"]
        assert p.resolve().is_relative_to(real.resolve())
        meta=get(p/"sample.json")
        h=digest(read_gray(p/"image.pgm").tobytes())
        assert meta["image_pixels_sha256"]==h
        add(item,meta,item["split"],h,sha(p/"labels.u32"))
    files=[Path(__file__).resolve(),HERE/"v37/freeze.json",destination/"manifest.json",OLD/"second/manifest.json"]
    out={}
    with ZipFile(BASE/"benchmark.zip")as archive:
        original=[s for s in json.loads(archive.read("manifest.json"))["samples"]if s["split"]=="test"]
        sets=dict(original=original,second=get(OLD/"second/manifest.json")["samples"],fresh=get(destination/"manifest.json")["samples"])
        for suite,rows in sets.items():
            tally=[]
            first=SIM_START[suite]
            for i,(item,number) in enumerate(zip(rows,range(first,first+108),strict=True)):
                root=(destination if suite=="fresh"else OLD/suite)
                p=root/item["dir"]
                assert p.resolve().is_relative_to(root.resolve()) and item["dir"]==f"synthetic-{number}"
                r,meta,ref=synthetic_row(number,"test",item,lambda name:(p/name).read_bytes())
                if suite=="original":
                    for k,blob in ref.items():assert blob==archive.read(item["dir"]+"/"+k)
                meta=scenario(i,r,meta)
                add(r,meta,suite,r["original"],digest(ref["labels.u32"]))
                mode=[meta[k] for k in ("preset","look","layout","case")]
                files+=[p/t for t in set(FIELDS)|{"sample.json"}]
                job=(D if suite=="fresh"else OLD)/"prepared"/item["id"]
                if suite=="fresh"and not (job/"contrast.pgm").exists():
                    run_rust(RUNNER,"prepare",p,job)
                assert read_gray(job/"contrast.pgm").shape==(256,384)
                files.append(job/"contrast.pgm")
                tally.append(dict(id=r["id"],seed=number,case=mode,raw=r["original"],labels=digest(ref["labels.u32"])))
            assert len(tally)==108
            out[suite]=tally
            print(suite,len(tally),Counter(z["case"][0]for z in tally),flush=True)
    assert len(raw_hashes)==len(label_hashes)==len(registry.ids)==1062
    put(STAMP,dict(token=token,at=now(),sets=out,inputs=signature(files),image_count=len(raw_hashes),id_count=len(label_hashes)))
    print("All 1062 original images, ID rasters, splits and sample IDs checked",flush=True)

if __name__=="__main__":main()
