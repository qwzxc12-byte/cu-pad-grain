"""Supplemental visible-line objectives on the shared hybrid. One CUDA worker after simulation."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v36.photo import *
import random,gc,traceback

D=REAL
LEDGER=D/"events.jsonl"
SPECS=D/"design.json"
RUNS=D/"jobs"


def schedule():
    order=[]
    for seed in SEEDS:
        tags=list(MODES)
        random.Random(36009+seed).shuffle(tags)
        order+=[(m,seed)for m in tags]
    return [(m,s,8)for m,s in order if s==SEEDS[0]]+[(m,s,32)for m,s in order]


def inputs():
    if not (OUT/"v36/dev/summary.json").is_file():raise RuntimeError("Finish synthetic development first")
    if not (OUT/"v36/dev/report.json").is_file():raise RuntimeError("Verify development measures first")
    checked(get(DATA/"manifest.json")["inputs"])
    checked(get(DATA/"manifest.json")["protected"])
    md=get(OUT/"hold/review.json")["budgets"]["1"]["100"]
    assert sorted(md["indices"])==list(range(136))
    train=set(r["doi"]for r in META["train"])
    evalset={r["doi"]for q in ("tune","heldout_metadata")for r in META[q]}
    assert len(train)==23 and not train&evalset
    assert get(OUT/"v34/summary.json")["rows"]["hybrid"]["rate"]==LR
    return signature([HERE/p for p in ("v36/photo-plan.md","v36/photo.py","v36/train_photo.py","v36/upsample.py",
                    "common.py","learn.py","models.py","v35/pools.py","score.py")]+
        [DATA/"train.npy",DATA/"tune.npy",DATA/"index.json",OUT/"v35/fields/recommendation.json",
                    OUT/"v36/dev/summary.json",OUT/"v36/dev/report.json",OUT/"hold/review.json"])


def smoke(train,dev,finger):
    helper=D/"smoke"
    f=helper/"result.json"
    if f.exists():
        assert get(f)["inputs"]==finger
        return
    helper.mkdir(parents=True,exist_ok=True)
    configure(SEEDS[0])
    time0=perf_counter()
    a=Fit("V",SEEDS[0])
    v=a.epoch(train,1,limit=3)
    r=dict(cfg=dict(mode="V",type="smoke"),epoch=1)
    save_snapshot(helper/"resume.pt",a.m,a.opt,a.sched,r)
    v1=a.epoch(train,2,limit=3)
    b=Fit("V",SEEDS[0])
    rec,_=resume(helper/"resume.pt",b.m,b.opt,b.sched,r["cfg"])
    assert rec==r
    v2=b.epoch(train,2,limit=3)
    assert v1==v2 and all(torch.equal(s,t)for s,t in zip(a.m.state_dict().values(),b.m.state_dict().values(),strict=True))
    print("Photo restore check passed",v1["loss"],flush=True)
    trials={}
    for q in MODES:
        net=Fit(q,SEEDS[0])
        start=perf_counter()
        loss=net.epoch(train,1,limit=2)
        with torch.inference_mode():
            pred=net.m.eval()(normalize(torch.from_numpy(dev[:2,:1]).float().cuda()/255))
            assert pred.shape==(2,9,192,192)and torch.isfinite(pred).all()
        trials[q]=dict(score=loss,seconds=perf_counter()-start)
    put(f,dict(inputs=finger,arms=trials,seconds=perf_counter()-time0,resume=True))


def train_one(mode,seed,end,arr,dev,token):
    ident=key(mode,seed)
    cfg=dict(id=ident,mode=mode,seed=seed,architecture="hybrid",lr=LR,heads=HEADS[mode],
          batch=4,steps=34,epochs=32,schedule="cosine .06",weight_decay=.005,design=token)
    home=RUNS/ident
    home.mkdir(parents=True,exist_ok=True)
    status=home/"run.json"
    file=home/"model.pt"
    if status.exists():
        rec=get(status)
        if rec["cfg"]!=cfg:raise RuntimeError("Incompatible run")
        if rec["epoch"]>=end:
            assert rec["sha256"]==sha(file)
            return rec
    if (HERE/"v37/freeze.json").exists():raise RuntimeError("Already frozen")
    now0=now()
    print(ident,"to",end,now0,flush=True)
    log(LEDGER,dict(event="start",at=now0,id=ident,end=end))
    torch.cuda.empty_cache()
    torch.cuda.reset_peak_memory_stats()
    fit=Fit(mode,seed)
    snap=home/"resume.pt"
    if snap.exists():
        r,_=resume(snap,fit.m,fit.opt,fit.sched,cfg)
        log(LEDGER,dict(id=ident,event="resume",at=now(),epoch=r["epoch"]))
    else:
        assert not status.exists()
        r=dict(cfg=cfg,started=now0,epoch=0,loss=[],history=[],train_seconds=0.,validation_seconds=0.,
               max_mib=0.,max_reserved_mib=0.,params=sum(v.numel()for v in fit.m.parameters()))
    for ep in range(r["epoch"]+1,end+1):
        t=perf_counter()
        loss=fit.epoch(arr,ep)
        seconds=perf_counter()-t
        r["train_seconds"]+=seconds
        r["epoch"]=ep
        r["loss"].append(dict(epoch=ep,seconds=seconds,**loss))
        if ep%8==0:
            t=perf_counter()
            opts=validate(fit.m,dev,META["tune"])
            assert len(opts)==3 and {v["cut"]for v in opts}=={.18,.30,.42}
            r["validation_seconds"]+=perf_counter()-t
            r["history"].append(dict(epoch=ep,options=opts))
            r.update(dev=opts[0],max_mib=max(r["max_mib"],torch.cuda.max_memory_allocated()/2**20),
                     max_reserved_mib=max(r["max_reserved_mib"],torch.cuda.max_memory_reserved()/2**20))
            save_snapshot(snap,fit.m,fit.opt,fit.sched,r)
            log(LEDGER,dict(id=ident,event="checkpoint",at=now(),epoch=ep,dev=opts[0]))
            print(ident,"epoch",ep,"tile F1",round(opts[0]["f1"],5),"weak",round(opts[0]["weak_recall"],5),
                  "train",round(r["train_seconds"],2),flush=True)
    assert r["epoch"]==end and len(r["loss"])==end
    state=dict(model=fit.m.state_dict(),cfg=cfg,epoch=end,cut=r["dev"]["cut"])
    atomic_save(state,file)
    r.update(ended=now(),status="complete"if end==32 else "screen",model_bytes=file.stat().st_size,sha256=sha(file),
             process_peak_mib=process_memory())
    if end==8:
        atomic_save(state,home/"screen.pt")
        put(home/"screen.json",dict(r,screen_sha=sha(home/"screen.pt")))
    put(status,r)
    log(LEDGER,dict(id=ident,event=r["status"],epoch=end,at=now(),sha256=r["sha256"]))
    return r


def main():
    check_cpu()
    params=inputs()
    D.mkdir(exist_ok=True,parents=True)
    arr=prepare(np.load(DATA/"train.npy",allow_pickle=False))
    dev=np.load(DATA/"tune.npy",allow_pickle=False)
    assert len(arr)==136 and len(dev)==24
    smoke(arr,dev,params)
    spec=dict(inputs=params,order=[list(q)for q in schedule()],env=environment(),smoke=sha(D/"smoke/result.json"))
    if SPECS.is_file():assert get(SPECS)==spec
    else:put(SPECS,spec)
    token=sha(SPECS)
    if "--smoke"in sys.argv:return
    data={}
    for i,(m,s,n)in enumerate(schedule()):
        if i==len(MODES):
            first={k:get(RUNS/k/"screen.json")for k in data}
            assert len(first)==7 and all(r["epoch"]==8 and np.isfinite(r["dev"]["f1"]) for r in first.values())
            assert all(sha(RUNS/k/"screen.pt")==v["screen_sha"]for k,v in first.items())
            put(D/"screen.json",dict(token=token,runs=first))
            print("7 screens complete",flush=True)
        try:
            data[key(m,s)]=train_one(m,s,n,arr,dev,token)
        except Exception:
            log(LEDGER,dict(id=key(m,s),event="failed",at=now(),trace=traceback.format_exc()[-2000:]))
            raise
        gc.collect()
    assert len(data)==21 and all(r["epoch"]==32 for r in data.values())
    put(D/"trained.json",dict(token=token,runs=data))
    print("21 complete models",sum(v["train_seconds"] for v in data.values()),flush=True)


if __name__=="__main__":main()
