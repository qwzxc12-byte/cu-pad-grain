"""Pre-registered sequential synthetic study. No final sources or thresholds are loaded."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v36.multi import *
from v36.upsample import LocalLinks
from learn import save_snapshot,resume,atomic_save
import gc,random,traceback
from collections import defaultdict
from functools import lru_cache
from statistics import mean

EVENTS=BASE/"events.jsonl"
DESIGN=BASE/"design.json"
JOBS=BASE/"jobs"


def key(tag,seed):
    return f"links-{tag}-s{seed}"


def schedule():
    order=[]
    for s in SEEDS:
        block=list(TAGS)
        random.Random(s+3600).shuffle(block)
        order+=list((a,s)for a in block)
    tasks=[(t,s,4)for t,s in order if s==SEEDS[0]]
    tasks.extend((t,s,16 if t in WARM else 32)for t,s in order)
    return tasks


def design():
    if not (BASE/"fast/result.json").is_file():raise ValueError("Missing accelerated training smoke")
    for f in [BASE/"fast/result.json",BASE/"smoke/upsample.json"]:
        checked(get(f)["inputs"])
    checked(get(DATA/"manifest.json")["protected"])
    checked(get(BASE/"train.json")["inputs"])
    assert sha(STORE)==get(BASE/"train.json")["sha256"]
    checked(get(DATA/"synth.json"))
    refs=[HERE/x for x in ("common.py","learn.py","v36/plan.md","v36/targets.py","v36/multi.py",
                            "v36/upsample.py","v36/train.py")]
    refs+=[BASE/"train.json",BASE/"fast/result.json",BASE/"smoke/upsample.json",
           TOOLS/"grain_links.py",TOOLS/"cu_affinity.py",S33/"synth-fit/linksB/parameters.json",
           OUT/"history/contacts/comparison.json",OUT/"size-limits.json"]
    refs+=[parent(s)[0]for s in SEEDS]
    env=environment()
    config=dict(inputs=signature(refs),env=env,order=[list(t)for t in schedule()],training=(get(BASE/"train.json")["sha256"]),
                train_count=N,tune_count=18,schedule="4 screen, 32 scratch, 16 transfer",seed=list(SEEDS))
    if DESIGN.exists():
        if get(DESIGN)!=config:raise ValueError("Incompatible inputs")
    else:
        if (HERE/"v37/freeze.json").exists():raise RuntimeError("Already frozen")
        put(DESIGN,config)
    return sha(DESIGN)


@lru_cache(1)
def dev():
    limit=get(OUT/"size-limits.json")["limits_nm"][0]
    group=[]
    for i in range(740000,740018):
        with np.load(DATA/"sim-tune"/f"synthetic-{i}.npz",allow_pickle=False)as z:
            group.append(create(z["gray"],z["labels"],z["valid"],z["weak"],float(z["area"]),limit))
    return torch.from_numpy(np.stack(group))


@torch.inference_mode()
def assess(model,tag):
    """Only an early finite-loss and learning check. No region or candidate selection here."""
    model.eval()
    stats=defaultdict(float)
    for row in dev().split(BATCH):
        data=row.to("cuda",dtype=torch.float32)
        p=model(data[:,:1])
        n,parts=objective(p,data,tag)
        truth=data[:,2:3]>0
        active=data[:,1:2]>0
        labels=p[:,8:9]>=0
        stats["objective"]+=float(n)*len(row)/18
        stats["tp"]+=int((truth&labels&active).sum())
        stats["pos"]+=int((labels&active).sum())
        stats["true"]+=int((truth&active).sum())
    stats["wall_f1"]=2*stats["tp"]/(stats["pos"]+stats["true"])
    if not np.isfinite(stats["objective"]) or not 0<=stats["wall_f1"]<=1:raise ValueError("Invalid dev")
    return dict(stats)


def train(arr,tag,seed,limit,token):
    ident=key(tag,seed)
    p=JOBS/ident
    epochs=16 if tag in WARM else 32
    lr=.0003 if tag in WARM else .0015
    spec=dict(arch=tag,id=ident,seed=seed,design=token,parent=parent(seed)[1]if tag in WARM else None,
              epochs=epochs,batch=BATCH,steps=N//BATCH,optimizer="AdamW",weight_decay=.005,lr=lr,
              min_lr_ratio=.08,ema=True,deterministic=True,heads=HEADS[tag])
    p.mkdir(exist_ok=True,parents=True)
    target=p/"run.json"
    snapshot=p/"resume.pt"
    if target.exists():
        rec=get(target)
        if spec!=rec["cfg"]:raise ValueError("Different run config")
        if rec["epoch"]>=limit:
            assert rec["sha256"]==sha(p/"model.pt")
            return rec
    if (HERE/"v37/freeze.json").exists():
        raise RuntimeError("Model selection already sealed")
    torch.cuda.empty_cache()
    torch.cuda.reset_peak_memory_stats()
    start=now()
    print(start,ident,limit,flush=True)
    log(EVENTS,dict(event="start",at=start,id=ident,limit=limit))
    job=Fit(tag,seed,lr,epochs,engine=LocalLinks)
    if snapshot.is_file():
        record,extra=resume(snapshot,job.net,job.optim,job.sched,spec)
        job.recover(extra)
        del extra
        if job.ema.updates!=record["epoch"]*spec["steps"]:raise ValueError("Invalid EMA checkpoint")
        log(EVENTS,dict(id=ident,event="resume",at=now(),epoch=record["epoch"]))
    else:
        if target.is_file():raise ValueError("Missing screen snapshot")
        record=dict(started=start,cfg=spec,history=[],loss=[],epoch=0,train_seconds=0.,validation_seconds=0.,
            params=sum(z.numel()for z in job.net.parameters()),max_mib=0.,max_reserved_mib=0.)
    if record["epoch"]>limit:raise ValueError("Wrong training stage")
    for ep in range(record["epoch"]+1,limit+1):
        t=perf_counter()
        scores=job.epoch(arr,ep)
        elapsed=perf_counter()-t
        record["epoch"]=ep
        record["train_seconds"]+=elapsed
        record["loss"].append(dict(epoch=ep,seconds=elapsed,**scores))
        log(EVENTS,dict(id=ident,at=now(),event="epoch",epoch=ep,seconds=elapsed,loss=scores["loss"]))
        if ep%4==0:
            t=perf_counter()
            dev_score=assess(job.ema.model,tag)
            record["validation_seconds"]+=perf_counter()-t
            record["history"].append(dict(epoch=ep,**dev_score))
            record.update(max_mib=max(record["max_mib"],torch.cuda.max_memory_allocated()/2**20),
                          max_reserved_mib=max(record["max_reserved_mib"],torch.cuda.max_memory_reserved()/2**20))
            save_snapshot(snapshot,job.net,job.optim,job.sched,record,job.extra())
            log(EVENTS,dict(event="checkpoint",at=now(),id=ident,epoch=ep,check=dev_score))
            print(ident,"epoch",ep,"loss",round(scores["loss"],5),"check wall",round(dev_score["wall_f1"],5),
                  "seconds",round(record["train_seconds"],2),"peak",round(record["max_mib"],2),flush=True)
    assert len(record["loss"])==limit and job.ema.updates==limit*spec["steps"]
    state=dict(cfg=spec,model=job.ema.model.state_dict(),epoch=limit,updates=job.ema.updates)
    file=p/"model.pt"
    atomic_save(state,file)
    done=limit==epochs
    record.update(status="complete" if done else "screen",model_bytes=file.stat().st_size,
        ended=now(),sha256=sha(file),process_peak_mib=process_memory())
    put(target,record)
    if not done:
        atomic_save(state,p/"screen.pt")
        put(p/"screen.json",dict(record,screen_sha=sha(p/"screen.pt")))
    log(EVENTS,dict(id=ident,event=record["status"],at=now(),epoch=limit,sha=record["sha256"]))
    return record


def main():
    token=design()
    data=np.load(STORE,mmap_mode="r",allow_pickle=False)
    print("v36 registered",token,environment(),flush=True)
    runs={}
    for i,(tag,s,limit)in enumerate(schedule()):
        if i==len(TAGS):
            screens={k:get(JOBS/k/"screen.json")for k in runs}
            assert len(screens)==len(TAGS)
            for k,v in screens.items():
                assert v["epoch"]==4 and v["screen_sha"]==sha(JOBS/k/"screen.pt")
                assert v["history"][-1]["tp"]>0 and v["max_mib"]<environment()["gpu_mib"]
            put(BASE/"screen.json",dict(token=token,records=screens))
            print("All eight synthetic screens passed",flush=True)
            if "--screen-only"in sys.argv:return
        try:
            record=train(data,tag,s,limit,token)
            runs[key(tag,s)]=record
        except Exception:
            log(EVENTS,dict(id=key(tag,s),event="failed",at=now(),trace=traceback.format_exc()[-3000:]))
            raise
        gc.collect()
    assert len(runs)==24 and all(v["status"]=="complete"for v in runs.values())
    assert all(sha(JOBS/k/"model.pt")==v["sha256"]for k,v in runs.items())
    assert sum(v["epoch"]for v in runs.values())==672
    put(BASE/"trained.json",dict(token=token,records=runs))
    print("Complete",len(runs),"training hours",sum(v["train_seconds"]for v in runs.values())/3600,flush=True)


if __name__=="__main__":main()
