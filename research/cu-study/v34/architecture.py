"""Two-rate blocked study, fixed shortlist, and three paired training seeds."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from common import *
from learn import *
from models import ARCHS,FAMILY
from score import allowed
import traceback

D=OUT/"v34"
RATES=(.0006,.0015)
LEDGER=D/"events.jsonl"
FILES=[HERE/name for name in ("models.py","learn.py","common.py","score.py","prepare.py","PROTOCOL.md",
                              "v34/architecture.py","v34/plan.md")]+[
    TOOLS/name for name in ("grain_zpr19.py","grain_nn.py","label192/arch192.py","label192/common192.py")]
KEY=signature(FILES+[DATA/"manifest.json"])
RDATA=get(DATA/"index.json")


def paths(a,i,seed):
    return D/f"{a}-r{i}-s{seed}"


def trial(a,i,seed,until,train,dev):
    folder=paths(a,i,seed)
    folder.mkdir(exist_ok=True)
    run_id=folder.name
    cfg=dict(id=run_id,arch=a,init="random",lr=RATES[i],seed=seed,epochs=32,batch=4,precision="bf16",
             labels=136,inputs=KEY)
    summary=folder/"run.json"
    if summary.is_file():
        row=get(summary)
        if row["cfg"]!=cfg:raise ValueError("Changed experiment")
        if row["epoch"]>=until:
            if sha(folder/"model.pt")!=row["sha256"]:raise ValueError("Changed weights")
            return row
    log(LEDGER,dict(id=run_id,at=now(),stage=until,event="starting"))
    print(now(),run_id,"to",until,flush=True)
    m,opt,sched=start(a,seed,RATES[i])
    snap=folder/"resume.pt"
    if snap.exists():
        row,_=resume(snap,m,opt,sched,cfg)
        log(LEDGER,dict(id=run_id,at=now(),event="restored",epoch=row["epoch"]))
    else:
        row=dict(cfg=cfg,started=now(),epoch=0,loss=[],history=[],train_seconds=0.,validation_seconds=0.,
                 params=sum(p.numel() for p in m.parameters()),max_mib=0.,max_reserved_mib=0.)
    for ep in range(row["epoch"]+1,until+1):
        t=perf_counter()
        loss=fit_epoch(m,opt,sched,train,seed,ep)
        if not np.isfinite(loss):raise ValueError("non-finite training")
        row["train_seconds"]+=perf_counter()-t
        row["loss"].append(loss)
        row["epoch"]=ep
        if ep%8==0:
            t=perf_counter()
            choices=validate(m,dev,RDATA["tune"])
            row["validation_seconds"]+=perf_counter()-t
            row["history"].append(dict(epoch=ep,options=choices))
            row.update(dev=choices[0],max_mib=max(row["max_mib"],torch.cuda.max_memory_allocated()/2**20),
                       max_reserved_mib=max(row["max_reserved_mib"],torch.cuda.max_memory_reserved()/2**20))
            print(run_id,"epoch",ep,"loss",round(loss,4),"score",
                  [round(choices[0][k],5) for k in ("quality","f1","precision","weak_recall","unique")],
                  "train",round(row["train_seconds"],2),flush=True)
            save_snapshot(snap,m,opt,sched,row)
            log(LEDGER,dict(id=run_id,at=now(),event="checkpoint",epoch=ep,dev=choices[0]))
    path=folder/"model.pt"
    atomic_save(dict(model=m.state_dict(),arch=a,cut=row["dev"]["cut"],seed=seed,epoch=until),path)
    row.update(ended=now(),sha256=sha(path),model_bytes=path.stat().st_size,
               process_peak_mib=process_memory(),status="screen" if until==8 else "complete")
    put(summary,row)
    if until==8:
        put(folder/"screen.json",row)
    log(LEDGER,dict(id=run_id,at=now(),event=row["status"],sha=row["sha256"]))
    return row


def run_block(work,stage,train,val):
    order=list(work)
    random.Random(413002+stage).shuffle(order)
    for a,i,seed,limit in order:
        try:
            trial(a,i,seed,limit,train,val)
        except Exception as e:
            error=dict(at=now(),id=paths(a,i,seed).name,stage=stage,event="failed",
                       message=str(e)[:500],trace=traceback.format_exc()[-1500:])
            log(LEDGER,error)
            print(error,flush=True)
            if not isinstance(e,torch.cuda.OutOfMemoryError):
                raise
            gc.collect()
            torch.cuda.empty_cache()


def main():
    D.mkdir(exist_ok=True)
    checked(get(DATA/"manifest.json")["inputs"])
    env=environment()
    if not (D/"design.json").exists():
        put(D/"design.json",dict(at=now(),env=env,files=KEY,architectures=ARCHS,seeds=SEEDS,lrs=RATES))
    else:checked(get(D/"design.json")["files"])
    train=pack(np.load(DATA/"train.npy",allow_pickle=False))
    dev=np.load(DATA/"tune.npy",allow_pickle=False)
    seed=SEEDS[0]
    run_block([(a,i,seed,8) for a in ARCHS for i in range(2)],1,train,dev)
    rates={}
    for a in ARCHS:
        def rank(i):
            d=get(paths(a,i,seed)/"screen.json")["dev"]
            return d["quality"],d["precision"],-i
        rates[a]=max(range(2),key=rank)
    put(D/"rates.json",rates)
    print("Selected learning rates",rates,flush=True)
    for j,s in enumerate(SEEDS):
        run_block([(a,rates[a],s,32) for a in ARCHS],2+j,train,dev)
    info={}
    for a in ARCHS:
        rows=[get(paths(a,rates[a],s)/"run.json") for s in SEEDS]
        if not all(r["epoch"]==32 for r in rows):raise ValueError("Incomplete formal run")
        m={k:[r["dev"][k] for r in rows] for k in rows[0]["dev"] if k!="cut"}
        info[a]=dict(mean={k:float(np.mean(v)) for k,v in m.items()},
                     sd={k:float(np.std(v,ddof=1)) for k,v in m.items()},
                     family=FAMILY[a],rate=RATES[rates[a]],params=rows[0]["params"],
                     ids=[r["cfg"]["id"] for r in rows])
    for v in info.values():v["eligible"]=allowed(v["mean"],info["ds"]["mean"])
    order=sorted(info,key=lambda a:(not info[a]["eligible"],-info[a]["mean"]["quality"],
                                    -info[a]["mean"]["precision"],info[a]["params"],a))
    put(D/"summary.json",dict(rows=info,ranking=order,finished=now()))
    checked(KEY)
    print(now(),"Completed",order,flush=True)


if __name__=="__main__":
    main()
