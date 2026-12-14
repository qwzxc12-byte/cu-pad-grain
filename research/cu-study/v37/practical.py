"""Time one method and one device in a fresh interpreter. Resumable per-field records, no training."""
from pathlib import Path
import sys,os
from time import perf_counter
BEFORE_IMPORT=perf_counter()
if __name__=="__main__" and ("cpu"in sys.argv or "--check"in sys.argv):os.environ["CUDA_VISIBLE_DEVICES"]="-1"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37.product import *
from predict import dev_fields,batches,adaptive,window
from domain import edges
from statistics import median
from v37.simulation import cases
from score import rule
import traceback
IMPORT_S=perf_counter()-BEFORE_IMPORT

PRACTICE=D/"operation"
TAGS=("cu33","v36","v35")
DEVICES=("cpu","cuda")
REPEATS=3
PROBE_SHAPE=(192,256)
LARGE=(2048,3072)
LOG=PRACTICE/"events.jsonl"


def files(tag):
    out=[MODELS["cu33"],HERE/"v37/product.py",HERE/"v37/practical.py",HERE/"predict.py",HERE/"fieldwork.py",
         HERE/"v37/registry.py",HERE/"v37/simulation.py",D/"generated.json",LOCK,TOOLS/"grain_zpr19.py",
         TOOLS/"grain_cu.py",TOOLS/"grain_contours.py",TOOLS/"grain_annotation.py",TOOLS/"evaluate_cu33.py"]
    for q in ("V",)if tag=="v36"else ("pseudo",)if tag=="v35"else ():
        stage,key=SINGLE[q]
        out.extend([root(stage)/key/"model.pt",root(stage)/key/"run.json"])
    return out


def references(tag,key):
    if tag=="cu33":path=OLD/"tune/cu33";index="labels"
    if tag=="v36":path=V36/"real/fields"/SINGLE["V"][1];index="add"
    if tag=="v35":path=V35/"fields/pairs"/SINGLE["pseudo"][1]/"mix25";index="labels"
    with np.load(path/(key+".npz"),allow_pickle=False)as z:
        return z[index]


def probe(raw):
    h,w=PROBE_SHAPE
    assert h<=raw.shape[0] and w<=raw.shape[1]
    x=np.ascontiguousarray(raw[:h,:w])
    return arrays(x,x.copy(),np.ones_like(x,bool))


def product_inference(tag,model,extra,f,events):
    if tag=="cu33":
        y,_,tr=infer(model,f["raw"],f["contrast"],f["roi"])
        return check_label(y,f),tr
    if tag=="v36":return standalone(model,extra,f,events)
    if tag!="v35":raise KeyError(tag)
    route,v=active(model,f)
    ds=boundary_scores(model,f["contrast"])
    if route=="cu_microscope":
        base=prob33(model,f,ds)
        p=tiled(extra,f["raw"],events=events)[0]
        y=calibrated_pair(refined(base,p,"v35"),f)
    else:
        meta={}
        y=native_regions(model.grain_links,f["raw"],f["roi"],meta)
        assert meta["route"]==route and y is not None
    return check_label(y,f),dict(route=route,affinity_score=v)


def get_timing(tag,device,main,aux,f):
    input_only=arrays(f["raw"],f["contrast"],f["roi"])
    events=[]
    sync(device)
    t=perf_counter()
    y,q=product_inference(tag,main,aux,input_only,events)
    sync(device)
    sec=perf_counter()-t
    return y,dict(route=q["route"],seconds=sec,gate=q["affinity_score"],events=events)


def memory(device):
    return dict(process_mib=process_memory(),allocated_mib=torch.cuda.max_memory_allocated()/2**20 if device=="cuda"else None,
                reserved_mib=torch.cuda.max_memory_reserved()/2**20 if device=="cuda"else None)


def models(tag,device):
    main=open_legacy("cu33",device)
    aux=None
    if tag!="cu33":aux,_=open_single("V" if tag=="v36" else "pseudo",device)
    return main,aux


def recover(model,raw,device):
    """Controlled failpoints are local to this call. No system or device memory pressure is forced."""
    crops=np.stack([np.ascontiguousarray(np.rot90(raw[:192,:192],i))for i in range(4)])
    compare=batches(model,crops)
    def smaller(m,v):
        if len(v)>1:raise torch.cuda.OutOfMemoryError("injected batch OOM")
        return batches(m,v)
    def unavailable(m,v):
        if next(m.parameters()).is_cuda:raise torch.cuda.OutOfMemoryError("injected GPU unavailable")
        return batches(m,v)
    def one(m,v):raise torch.cuda.OutOfMemoryError("injected final OOM")
    attempts=[]
    a=adaptive(model,crops,attempts,op=smaller)
    error=float(np.max(np.abs(a-compare)))
    assert len(attempts)==3 and error<1e-4
    events=[]
    try:adaptive(model,crops[:1],events,op=one)
    except torch.cuda.OutOfMemoryError as exc:
        assert "Select CPU"in str(exc)
    else:raise AssertionError("Unannounced fallback")
    assert len(events)==1 and next(model.parameters()).device.type==device
    explicit=[];gap=None
    if device=="cuda":
        single=adaptive(model,crops[:1],explicit,op=unavailable,allow_cpu=True)
        assert [e["event"]for e in explicit]==["oom","cpu_requested"] and not next(model.parameters()).is_cuda
        gap=float(np.max(np.abs(single-compare[:1])))
        assert gap<1e-4
    return dict(injected=True,batch=attempts,batch_delta=error,stopped=events,opt_in=explicit,opt_delta=gap)


def large_image():
    # A repeated, low-pass synthetic texture exercises the microscope path and the full 6 MP field.
    case=next(cases("original",True))
    raw=case["raw"]
    h,w=LARGE
    tile=cv2.resize(raw,(768,512),interpolation=cv2.INTER_CUBIC)
    tile=cv2.GaussianBlur(tile,(5,5),1.0)
    sample=np.vstack([np.hstack([tile[::1-2*(j%2),::1-2*(i%2)]for i in range(4)])for j in range(4)])
    assert sample.shape==(h,w)
    roi=np.ones((h,w),bool)
    return arrays(sample,sample.copy(),roi)


def high(device):
    plan,token=locked()
    target=PRACTICE/"large"/device
    meta=target/"summary.json"
    spec=dict(device=device,token=token,source=signature(files("v36")),shape=list(LARGE))
    if meta.exists():
        r=get(meta);assert r["spec"]==spec;checked(r["files"]);print("Verified high-resolution input",device);return
    config()
    assert torch.cuda.is_available()==(device=="cuda")
    f=large_image()
    main,aux=models("v36",device)
    started=now()
    if device=="cuda":torch.cuda.reset_peak_memory_stats()
    record={};saved=[]
    for tag in ("cu33","v36"):
        out=target/(tag+".npz")
        if out.exists():
            g=read_npz(out,digest(json.dumps(spec,sort_keys=True).encode()))
            record[tag]=json.loads(str(g["metadata"]))
            assert g["labels"].shape==LARGE
        else:
            print("Starting",tag,device,LARGE,active(main,f),now(),flush=True)
            y,n=get_timing(tag,device,main,aux,f)
            assert y.shape==LARGE and np.count_nonzero(y)>100
            n.update(**memory(device),max_label=int(y.max()),unassigned=int(np.sum((y==0)&f["roi"])))
            record[tag]=n
            write_npz(out,key=digest(json.dumps(spec,sort_keys=True).encode()),metadata=json.dumps(n),labels=y)
        print(tag,device,"large",record[tag],flush=True)
        saved.append(out)
    if record["v36"]["route"]!="cu_microscope":
        sync(device)
        t=perf_counter()
        v=tiled(aux,f["raw"])
        sync(device)
        assert v.shape==(9,*LARGE) and np.isfinite(v).all()
        record["tiled_s"]=perf_counter()-t
    test=recover(aux,f["raw"],device)
    put(meta,dict(spec=spec,raw=digest(f["raw"].tobytes()),generated="Synthetic mirrored 4 x 4, blur 1 px, contrast=raw, full ROI",
         tiles=int(np.prod([len(window(i)[0])for i in LARGE])),started=started,completed=now(),results=record,oom_test=test,files=signature(saved)))
    print("High-resolution and controlled failure checks complete",device,flush=True)


def benchmark(tag,device):
    assert tag in TAGS and device in DEVICES
    _,token=locked()
    path=PRACTICE/device/tag
    card=path/"summary.json"
    spec=dict(device=device,tag=tag,token=token,inputs=signature(files(tag)),repeats=REPEATS)
    if card.exists():
        prev=get(card);assert prev["spec"]==spec;checked(prev["files"]);print("already verified",tag,device);return
    stamp=digest(json.dumps(spec,sort_keys=True).encode())
    config()
    assert torch.cuda.is_available()==(device=="cuda")
    if device=="cuda":torch.cuda.reset_peak_memory_stats()
    fs=dev_fields()
    started=now()
    t=perf_counter()
    base,second=models(tag,device)
    sync(device)
    load=perf_counter()-t
    _,first=get_timing(tag,device,base,second,probe(fs[0]["raw"]))
    results=[];saved=[];maps={}
    print("Ready",tag,device,started,"load",round(load,3),"first",round(first["seconds"],3),flush=True)
    for rep in range(REPEATS):
        for f in fs[rep:]+fs[:rep]:
            k=f["key"]
            folder=path/str(rep)
            dest=folder/(k+".npz");stampfile=dest.with_suffix(".json")
            if stampfile.exists():
                entry=get(stampfile)
                assert entry["key"]==k and entry["sha"]==sha(dest) and entry["stamp"]==stamp
                y=read_npz(dest,stamp)["labels"]
            else:
                at=now()
                y,detail=get_timing(tag,device,base,second,f)
                t=perf_counter()
                write_npz(dest,key=stamp,labels=y)
                store=perf_counter()-t
                assert np.array_equal(y,read_npz(dest,stamp)["labels"])
                m=references(tag,k)
                assert m.shape==y.shape
                diff=edges(y)^edges(m)
                entry=dict(key=k,stamp=stamp,sha=sha(dest),rep=rep,started=at,finished=now(),save=store,
                        height=y.shape[0],width=y.shape[1],id_diff=int(np.sum(y!=m)),edge_diff=int(diff.sum()),
                        valid_diff=int((diff&f["valid"]&f["core"]).sum()),**detail,**memory(device))
                put(stampfile,entry)
            h=digest(y.tobytes())
            if k not in maps:maps[k]=h
            assert maps[k]==h and entry["route"]=="cu_microscope"
            results.append(entry);saved.extend((dest,stampfile))
            print(rep,k,round(entry["seconds"],3),entry["valid_diff"],now(),flush=True)
    per={k:median(r["seconds"]for r in results if r["key"]==k)for k in maps}
    assert len(per)==4 and len(results)==4*REPEATS
    put(card,dict(spec=spec,started=started,ended=now(),files=signature(saved),results=results,medians=per,median=median(per.values()),
                 save=median(r["save"]for r in results),import_s=IMPORT_S,load=load,cold=first,**memory(device)))
    print("Completed timing",tag,device,round(median(per.values()),3),flush=True)


def check():
    config()
    assert not torch.cuda.is_available()
    fields=dev_fields()
    big=large_image()
    for tag in TAGS:
        assert signature(files(tag))
        for f in fields:assert references(tag,f["key"]).shape==f["raw"].shape
        model,second=models(tag,"cpu")
        if tag=="v36":
            print("high field",active(model,big),flush=True)
            print("batch tests",recover(second,fields[1]["raw"],"cpu")["batch_delta"],flush=True)
        f=probe(fields[0]["raw"])
        out,tr=get_timing(tag,"cpu",model,second,f)
        if tag!="cu33":
            r,trace=original(model,f,"cu33")
            p=tiled(second,f["raw"])[0]
            q,_=join(r,trace["route"],p,f,tag)
            assert np.array_equal(q["labels"],out)
        print("preflight",tag,out.shape,tr["route"],flush=True)
        del model,second
        gc.collect()


if __name__=="__main__":
    if "--check"in sys.argv:check()
    else:
        _,device,which=sys.argv
        log(LOG,dict(at=now(),device=device,task=which,event="start"))
        try:
            if which=="high":high(device)
            else:benchmark(which,device)
        except Exception:
            log(LOG,dict(at=now(),device=device,task=which,event="failure",detail=traceback.format_exc()[-1800:]));raise
        log(LOG,dict(at=now(),device=device,task=which,event="complete"))
