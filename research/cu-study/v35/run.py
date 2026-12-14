"""Sequential, dependency-aware, restartable study execution. No model selection from a test set."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v35.study import *
from learn import environment
from score import allowed
from statistics import mean,stdev
import random

V=("f1","precision","recall","weak_recall","unique","quality")
CORE=("hybrid","ds")
TRANSFER=("attention","segformer")
GROUPS={"loss":SINGLE,"domain":MIXED+("simfine",),"aux":("consistency","pseudo","uncertain","sslteacher")}
METHODS=("supervised","teacher","ssl")


def blocked(stage,entries,limit=32):
    tasks={t.id:t for t in entries}
    work=sorted(tasks)
    random.Random(351900+stage).shuffle(work)
    print("stage",stage,"conditions",len(work),"epochs",limit,now(),flush=True)
    made=set()
    def visit(t,n):
        if (t.id,n) in made:return
        if t.dep:visit(t.dep,32)
        safe_train(t,n)
        made.add((t.id,n))
    for k in work:visit(tasks[k],limit)
    put(D/f"stage-{stage}.json",dict(time=now(),limit=limit,runs=work,all=sorted(made)))


def primary_jobs():
    return [Experiment(a,m,s,p) for a in CORE for p in BUDGETS for m in METHODS for s in SEEDS]


def general_jobs():
    return [Experiment("r50",m,s) for s in SEEDS for m in ["supervised","coco","ssl","cocossl","sslteacher"]]


def sensitivity():
    return [Experiment("hybrid",m,pct=25,draw=int(k)) for k in pools.CHOICE["additional"] for m in METHODS]


def transfer_jobs():
    return [Experiment(a,m,s) for s in SEEDS for a in TRANSFER for m in METHODS]


def full_aux():
    return [Experiment(a,m,s) for s in SEEDS for a in CORE for m in ("sim","simfine","mixed","lowmix","consistency","pseudo","uncertain","sslteacher")]


def extra_pseudo():
    return [Experiment(a,m,pct=25) for a in CORE for m in ["pseudo","uncertain","consistency","sslteacher"]]


def screen_jobs():
    return [Experiment(a,m) for a in CORE for m in SINGLE+("randomize","stylemix","style","align")]+[Experiment("ds","deep")]


def train_selection():
    tasks=screen_jobs()
    chosen={}
    for a in CORE:
        base=validated(Experiment(a,"supervised"))["history"][0]["options"][0]
        for part,methods in [("loss",SINGLE+("deep",)),("domain",("randomize","stylemix","style","align"))]:
            options=[t for t in tasks if t.arch==a and t.mode in methods]
            rows=[]
            for t in options:
                v=get(t.path/"screen.json")["dev"]
                rows.append(dict(mode=t.mode,dev=v,eligible=allowed(v,base)))
            rows.sort(key=lambda v:(not v["eligible"],-v["dev"]["quality"],-v["dev"]["precision"],v["mode"]))
            chosen[a+"-"+part]=dict(candidates=rows,extend=[r["mode"] for r in rows[:2]])
    key=D/"screen-selection.json"
    if key.exists():assert chosen==get(key)
    else:put(key,chosen)
    return [Experiment(k.split("-")[0],m,s) for k,v in chosen.items() for m in v["extend"] for s in SEEDS]


def get_all():
    items=primary_jobs()+general_jobs()+sensitivity()+transfer_jobs()+full_aux()+extra_pseudo()+screen_jobs()+train_selection()
    todo={t.id:t for t in items}
    for t in list(todo.values()):
        if t.dep:todo[t.dep.id]=t.dep
    return todo


def desc(t,r):
    return dict(id=t.id,folder=t.path.as_posix(),arch=t.arch,mode=t.mode,pct=t.pct,draw=t.draw,seed=t.seed,
                epoch=r["epoch"],source=t.source,sha256=r["sha256"],dev=r["dev"],params=r["params"],
                max_mib=r["max_mib"],system_mib=r["process_peak_mib"],train_s=r["train_seconds"],
                model_bytes=r["model_bytes"],dependency=t.dep.id if t.dep else None)


def summary():
    todo=get_all()
    grouping={}
    info={}
    for i,t in sorted(todo.items()):
        r=validated(t,8 if t in screen_jobs() else 32)
        info[i]=desc(t,r)
        if t.mode in PRE or r["epoch"]<32:continue
        k=f"{t.arch}-{t.mode}-p{t.pct}-d{t.draw}"
        grouping.setdefault(k,[]).append(t)
    groups={}
    for k,ts in grouping.items():
        ids=[t.id for t in sorted(ts,key=lambda t:t.seed)]
        n=len(ids)
        assert n in (1,3)
        rows=[info[i]["dev"] for i in ids]
        g=groups[k]=dict(arch=ts[0].arch,mode=ts[0].mode,pct=ts[0].pct,draw=ts[0].draw,n=n,ids=ids)
        g["mean"]={m:mean(y[m] for y in rows) for m in V}
        g["sd"]={m:stdev(y[m] for y in rows) if n>1 else None for m in V}
    shortlist={}
    for a in CORE+TRANSFER+("r50",):
        pool=[(k,g) for k,g in groups.items() if g["arch"]==a and g["pct"]==100 and g["n"]==3 and g["mode"]!="sim"]
        base=groups[f"{a}-supervised-p100-d{DRAW}"]["mean"]
        for k,g in pool:g["eligible"]=allowed(g["mean"],base)
        pool.sort(key=lambda r:(not r[1]["eligible"],-r[1]["mean"]["quality"],-r[1]["mean"]["precision"],r[0]))
        shortlist[a]=[k for k,g in pool]
    put(D/"summary.json",dict(inputs=training_signature(),at=now(),runs=info,groups=groups,ranking=shortlist))
    print("Completed",len(info),"records",len(groups),"groups", {k:v[0]for k,v in shortlist.items()},flush=True)


def main():
    import argparse
    parser=argparse.ArgumentParser()
    parser.add_argument("--phase",choices=["start","more","finish","all","summary"],default="all")
    args=parser.parse_args()
    pools.verify()
    pools.prepare_sim()
    checked(get(ARCH/"design.json")["files"])
    assert get(ARCH/"summary.json")["ranking"][0]==CORE[0]
    assert (ARCH/"fields/summary.json").is_file()
    proof=get(D/"smoke.json")
    assert proof["inputs"]==training_signature() and proof["success"]
    key=D/"design.json"
    if key.is_file():checked(get(key)["inputs"])
    else:put(key,dict(at=now(),env=environment(),inputs=training_signature(),seeds=SEEDS,draw=DRAW,
                      main=CORE,models=TRANSFER,percentages=BUDGETS))
    if args.phase in ("start","all"):
        blocked(1,screen_jobs(),8)
        extended=train_selection()
        for i,s in enumerate(SEEDS):
            blocked(i+2,[t for t in primary_jobs() if t.seed==s])
        blocked(5,extended)
    if args.phase in ("more","all"):
        blocked(6,full_aux())
        blocked(7,extra_pseudo())
        blocked(8,sensitivity())
    if args.phase in ("finish","all"):
        blocked(9,transfer_jobs())
        blocked(10,general_jobs())
    if args.phase in ("summary","finish","all"):summary()
    checked(training_signature())


if __name__=="__main__":main()
