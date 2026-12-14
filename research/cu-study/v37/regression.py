"""One pass over the frozen real regression suite. No train, tuning or reselection."""
from pathlib import Path
import sys,os
os.environ["CUBLAS_WORKSPACE_CONFIG"]=":4096:8"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37.registry import *
from history import historical_fields
from audit_runs import close
from fieldwork import (evaluate_map,edges,aggregate,settings,torch,write_npz,read_npz,map_identity,
                       run_one,calibrated,calibrated_pair,cv2)
from v36 import photo_fields as photo
from time import perf_counter
from collections import Counter
from statistics import mean
import traceback

OUTPUT=D/"regression"
RUN=OUTPUT/"models"
EXTRA=OUTPUT/"extra"
EVENTS=OUTPUT/"events.jsonl"
DOCUMENT=OUTPUT/"reference.json"


def old_evaluation(cases,token):
    summary={}
    if DOCUMENT.exists():
        saved=get(DOCUMENT)
        assert saved["token"]==token
        return saved
    for name in OLD_TAGS:
        tr=OLD/"test"/name
        ref=get(tr/"result.json")
        rows=[]
        for f,r in zip(cases,ref["fields"],strict=True):
            assert f["key"]==r["key"] and f["doi"]==r["doi"]
            path=tr/(r["key"]+".npz")
            verify(path)
            with np.load(path,allow_pickle=False)as z:
                assert str(z["model"])==ref["sha256"]
                pred=z["labels"]
                trace=json.loads(str(z["trace"]))
            if name=="cu33":
                assert trace["route"]=="cu_microscope"
                pr=anchor(f)[0]
                assert pr.shape==pred.shape
            item=evaluate_map(f,edges(pred),True)
            assert item["counts"]==r["counts"]
            close(r["unique_f1"],item["unique"])
            rows.append(dict(item,trace=trace))
        q=aggregate(rows)
        for k,v in ref["paper_macro"].items():close(q["macro"][k],v)
        close(ref["field_unique_f1"],q["macro"]["unique"])
        summary[name]=q
        print("matched",name,q["macro"]["f1"],flush=True)
    assert len(cases)==14 and len(summary["cu33"]["papers"])==7
    assert sum(len(f["tiles"])for f in cases)==25
    put(DOCUMENT,dict(token=token,started=now(),scores=summary))
    return get(DOCUMENT)


def anchor(f):
    path=OUT/"history/cu33"/(f["key"]+".npz")
    with np.load(path,allow_pickle=False)as z:
        mixed=z["mix"]
        contour=z["cn"]
    with np.load(OLD/"test/cu33"/path.name,allow_pickle=False)as z:
        trace=json.loads(str(z["trace"]))
        assert trace["route"]=="cu_microscope"
        combined=np.clip(.55*z["ds"]+.45*contour,0,1)
        assert np.array_equal(combined,mixed)
    # Timing comes from a separate matched product benchmark. Do not double-count postprocessing.
    return mixed,0.


def alternative(rec,main,fields,token,condition,op):
    ident=rec["name"]
    source=RUN/ident
    parent=EXTRA/ident/condition
    loc=parent/"summary.json"
    if loc.is_file():
        r=get(loc)
        assert r["token"]==token and r["model"]==rec["sha"]
        checked(r["files"])
        return r
    paths=[]
    rows=[]
    for field in fields:
        path=source/(field["key"]+".npz")
        assert main["files"][path.as_posix()]==sha(path)
        with np.load(path,allow_pickle=False)as prior:
            t=prior["prob"]
        blob=parent/path.name
        stamp=map_identity(t,token,spec=rec,condition=condition)
        if blob.exists():
            label=read_npz(blob,stamp)["labels"]
        else:
            st=perf_counter()
            label=op(t,field)
            seconds=perf_counter()-st
            write_npz(blob,key=stamp,labels=label,post=seconds)
        assert label.shape==field["raw"].shape and not (label[~field["roi"]]>0).any()
        paths.append(blob)
        rows.append(evaluate_map(field,edges(label),True))
    r=dict(token=token,model=rec["sha"],files=signature(paths),score=aggregate(rows))
    put(loc,r)
    return r


def one(rec,doc,token,fields):
    ident=rec["name"]
    src=Path(rec["path"])
    assert verify(src/"model.pt")==rec["sha"]
    verify(src/"run.json")
    target=RUN/ident
    when=now()
    log(EVENTS,dict(at=when,event="start",id=ident))
    if rec["stage"]==36:
        tag=ident.split("-")[1]
        modes=["primary","common"]+(["add"]if tag=="V"else [])
        output=photo.run_job(tag,rec["seed"],fields,modes,target,token,suite="regression",anchor=anchor)
        assert output["spec"]["model"]==rec["sha"]
    else:
        output=run_one(src,target,fields,token,full=True)
        assert output["model"]==rec["sha"]
    assert rec["cut"]==output["cut"]
    primary=output["results"]["primary"]
    baseline={k:v for k,v in output["results"].items()}
    locations=[target/"summary.json"]
    if rec["stage"]==34:
        if rec["cut"]==.30:baseline["common"]=baseline["primary"]
        else:
            part=alternative(rec,output,fields,token,"common",lambda p,f:calibrated(p,f["roi"],.30))
            baseline["common"]=part["score"]
            locations.append(EXTRA/ident/"common/summary.json")
        if rec["seed"]==FIRST and rec["group"].split("-r")[0] in doc["compare_arch"]:
            part=alternative(rec,output,fields,token,"pair",lambda p,f:calibrated_pair(p,f))
            baseline["pair"]=part["score"]
            locations.append(EXTRA/ident/"pair/summary.json")
    if ident==SINGLE["pseudo"][1]:
        part=alternative(rec,output,fields,token,"mix",lambda p,f:calibrated_pair(refined(anchor(f)[0],p,AUX),f))
        baseline["mix"]=part["score"]
        locations.append(EXTRA/ident/"mix/summary.json")
    for name,result in baseline.items():
        assert len(result["fields"])==14 and len(result["papers"])==7
        if name!="raw":assert "f1_1"in result["macro"]
    report=dict(job=rec,inputs=signature(locations),results=baseline)
    out=OUTPUT/"index"/(ident+".json")
    put(out,report)
    log(EVENTS,dict(event="complete",id=ident,at=now(),sha=sha(out),f1=primary["macro"]["f1"]))
    return report


def order(doc):
    # Priority fixed by earlier selection. The remaining experimental arms are sorted by identity.
    first=[f"photo-V-s{s}"for s in SEEDS]+[v[1]for v in SINGLE.values()]
    second=[k for k,r in doc["regression"].items() if r["stage"]==34]
    third=[k for k,r in doc["regression"].items() if r["stage"]==35 and any(s in k for s in ("-ssl-","-teacher-","-supervised-"))]
    return list(dict.fromkeys([*first,*second,*sorted(third),*sorted(doc["regression"])]))


def main():
    doc,token=locked()
    settings(FIRST)
    cv2.setNumThreads(1)
    torch.use_deterministic_algorithms(True)
    if not torch.cuda.is_available():raise RuntimeError("CUDA is required by the selected design")
    files=signature([Path(__file__).resolve(),HERE/"v37/freeze.json"])
    record=OUTPUT/"run.json"
    registry=order(doc)
    assert len(registry)==243 and set(registry)==set(doc["regression"])
    if not record.exists():put(record,dict(token=token,inputs=files,order=registry,started=now()))
    else:
        assert get(record)["inputs"]==files and get(record)["order"]==registry
    fields=historical_fields()
    old_evaluation(fields,token)
    print("Frozen",token,"records",len(registry),flush=True)
    for i,ident in enumerate(registry):
        rec=doc["regression"][ident]
        dest=OUTPUT/"index"/(ident+".json")
        try:
            if dest.exists():
                r=get(dest)
                assert r["job"]==rec
                checked(r["inputs"])
            else:r=one(rec,doc,token,fields)
            print(i+1,ident,{op:round(v["macro"]["f1"],6)for op,v in r["results"].items()},now(),flush=True)
        except Exception:
            log(EVENTS,dict(at=now(),event="failure",id=ident,trace=traceback.format_exc()[-2500:]))
            raise
    put(OUTPUT/"complete.json",dict(token=token,files=signature([OUTPUT/"index"/(i+".json")for i in registry]),ended=now()))
    print("All models and the frozen product conditions evaluated",flush=True)

if __name__=="__main__":main()
