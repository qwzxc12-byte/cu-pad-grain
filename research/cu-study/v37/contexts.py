"""Read only the frozen public signals during inference. References are read by the separate scorer."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37.product import *
from collections import Counter
import traceback

HOLD=OUT/"hold"
ROOT37=D/"contexts"
STRESS=D/"robust"
METHOD_ORDER=("cu33","V","v36","r3","cu32","pseudo","v35","ds","resnet","segformer","hybrid","ssl")
STRESS_ORDER=("cu33","V","v36","ds","segformer","hybrid")
HISTORICAL=("cu33","r3","cu32")


def sources(group):
    plan,token=locked()
    if group=="external":
        doc=get(HOLD/"package.json")
        checked(doc["images"])
        for k in plan["holdout"]:
            f=doc["manifest"][k]
            path=HOLD/"signals"/(k+".npz")
            verify(path)
            with np.load(path,allow_pickle=False)as a:
                raw=a["raw"];contrast=a["contrast"]
            assert list(raw.shape)==f["shape"] and f["pixels"]==digest(raw.tobytes())
            yield k,arrays(raw,contrast,np.ones_like(raw,bool))
    elif group=="probe":
        info=get(BOOK/"sources.json")
        for k in plan["probes"]:
            p=S33/"stage"/(k+".npz")
            verify(p)
            with np.load(p,allow_pickle=False)as a:raw=a["raw"];contrast=a["contrast"]
            assert info["fields"][k]["pixels"]==digest(raw.tobytes())
            yield k,arrays(raw,contrast,np.ones_like(raw,bool))
    elif group in SETTINGS[1:]:
        record=get(STRESS/"inputs.json")
        assert record["token"]==token
        for row in record["rows"]:
            if row["condition"]!=group:continue
            k=row["key"]
            p=STRESS/"input"/group/(k+".npz")
            assert sha(p)==record["files"][p.as_posix()]
            z=read_npz(p,token)
            assert row["pixels"]==digest(z["raw"].tobytes()) and row["roi"]==digest(z["roi"].tobytes())
            yield k,arrays(z["raw"],z["contrast"],z["roi"])
    else:raise KeyError(group)


def location(group,tag,key):
    return ROOT37/group/tag/(key+".npz")


def archived(group,tag,k,f):
    assert group=="probe" and tag in ("cu32","r3")
    path=OLD/"probes"/f"{tag}-{k}.npz"
    verify(path)
    with np.load(path,allow_pickle=False)as z:y=check_label(z["labels"],f)
    info=get(OLD/"probes/contacts.json")["results"][tag]
    assert info["sha256"]==verify(MODELS[tag])
    return dict(labels=y),dict(**info["routes"][k],archived=True)


def by_id(group,tag,k):
    file=location(group,tag,k)
    with np.load(file,allow_pickle=False)as z:
        return {name:z[name] for name in z.files if name not in ("key","trace")},json.loads(str(z["trace"]))


def one(group,tag,records,device,spec):
    dest=ROOT37/group/tag
    report=dest/"summary.json"
    if report.exists():
        r=get(report)
        if r["spec"]!=spec:raise RuntimeError("Runner or inputs changed")
        checked(r["files"])
        print("verified",group,tag,len(r["cases"]),flush=True)
        return r
    skip=group=="probe" and tag in ("r3","cu32")
    variant=tag in ("v35","v36")
    config()
    start=now()
    timer=perf_counter()
    model=None
    if not skip and not variant:
        if tag in HISTORICAL:model=open_legacy(tag,device)
        else:model,cut=open_single(tag,device)
    sync(device)
    if device=="cuda":torch.cuda.reset_peak_memory_stats()
    load=perf_counter()-timer
    files=[]
    events=[]
    saved={}
    if variant:
        partner="V"if tag=="v36"else"pseudo"
        for name in (partner,"cu33"):
            earlier=get(ROOT37/group/name/"summary.json")
            assert earlier["spec"]==spec
            checked(earlier["files"])
    for i,(k,f)in enumerate(records):
        path=location(group,tag,k)
        files.append(path)
        identifier=map_identity(f["raw"],spec["token"],input_key=k,role=group,tag=tag,device=device,recipe=spec["recipe"],
                       contrast=digest(f["contrast"].tobytes()),roi=digest(f["roi"].tobytes()))
        if path.exists():
            block=read_npz(path,identifier)
            route=json.loads(str(block.pop("trace")))
        else:
            if skip:
                block,route=archived(group,tag,k,f)
            elif variant:
                base,tr=by_id(group,"cu33",k)
                aux,_=by_id(group,partner,k)
                block,route=join(base,tr["route"],aux["prob"],f,tag)
            elif tag in HISTORICAL:
                block,route=original(model,f,tag)
                if group=="probe":
                    file=OLD/"probes"/f"{tag}-{k}.npz"
                    verify(file)
                    with np.load(file,allow_pickle=False)as z:
                        a=z["labels"]
                        route["archived_id_diff"]=int((block["labels"]!=a).sum())
                        from domain import edges
                        route["archived_edge_diff"]=int((edges(block["labels"])!=edges(a)).sum())
            else:
                stress=group in SETTINGS[1:]
                block,route=predict_single(model,f,tag,.30 if stress else cut,events,not (stress and tag=="V"))
            write_npz(path,key=identifier,trace=json.dumps(route,ensure_ascii=False),**block)
        if "labels"in block:check_label(block["labels"],f)
        saved[k]=route
        if (i+1)%6==0:print(group,tag,i+1,now(),flush=True)
    card=dict(spec=spec,group=group,model=tag,device=device,cases=saved,files=signature(files),events=events,
          start=start,end=now(),load_s=load,gpu_mib=torch.cuda.max_memory_allocated()/2**20 if device=="cuda"else None,
          process_mib=process_memory())
    put(report,card)
    del model
    gc.collect()
    if device=="cuda":torch.cuda.empty_cache()
    print(group,tag,dict(Counter(r["route"] for r in saved.values())),card["end"],flush=True)
    return card


def main(task,device="cuda"):
    plan,token=locked()
    assert set(METHOD_ORDER)==set(METHODS)
    config()
    spec=dict(token=token,recipe=signature([Path(__file__).resolve(),HERE/"v37/product.py"]),device=device)
    if task=="support":groups=("external","probe")
    elif task=="stress":groups=SETTINGS[1:]
    else:raise KeyError(task)
    mark=ROOT37/(task+".json")
    expected={}
    for group in groups:
        records=list(sources(group))
        assert len(records)=={"external":18,"probe":6}.get(group,14)
        order=METHOD_ORDER if task=="support" else STRESS_ORDER
        for tag in order:
            log(ROOT37/"events.jsonl",dict(at=now(),event="start",suite=group,tag=tag))
            try:
                detail=one(group,tag,records,device,spec)
                assert len(detail["cases"])==len(records)
                filename=ROOT37/group/tag/"summary.json"
                expected[filename.as_posix()]=sha(filename)
                log(ROOT37/"events.jsonl",dict(at=now(),event="complete",suite=group,tag=tag))
            except Exception:
                log(ROOT37/"events.jsonl",dict(at=now(),event="failure",suite=group,tag=tag,reason=traceback.format_exc()[-2500:]))
                raise
    put(mark,dict(spec=spec,inputs=expected,ended=now()))
    print(task,"done",len(expected),flush=True)


def check():
    plan,token=locked()
    counts={}
    for name in ("external","probe",*SETTINGS[1:]):
        counts[name]=len(list(sources(name)))
    assert counts["external"]==18 and counts["probe"]==6 and sum(counts.values())==108
    p=np.array([[.1,.6,.9,.5]],"f")
    q=np.array([[.9,.6,.2,.7]],"f")
    for x,y in [("v36","add"),("v35","mix")]:
        assert np.array_equal(refined(p,q,x),photo.candidate_probability(p,q,None,y))
    fake=dict(raw=p,roi=np.ones_like(p,bool))
    only=np.array([[1,1,2,3]],"u4")
    for v in ("v36","v35"):
        out,z=join(dict(labels=only),"cu_affinities",None,fake,v)
        assert np.array_equal(out["labels"],only)and z["unchanged"]
    print("108 external, probe and stress inputs with verified paths, identity and graph policies",counts)

if __name__=="__main__":
    if "--check"in sys.argv:check()
    else:main(sys.argv[1])
