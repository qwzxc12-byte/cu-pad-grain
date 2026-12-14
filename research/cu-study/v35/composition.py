"""After the registered 35 ranking, complete a balanced replication of the training-paper subsets.
Does not read any held-out labels or alter the main run ledger, thresholds, ranking or test candidates.
"""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from common import *
from itertools import product
import random

OUT35=OUT/"v35"
AUX=OUT35/"composition"
ARCHS2=("ds","hybrid")
WAYS=("supervised","teacher","ssl")
MAIN=int(get(OUT/"hold/lock.json")["budget"])
DRAWS=tuple(sorted(map(int,get(OUT/"hold/review.json")["budgets"])))
assert MAIN==1 and DRAWS==tuple(range(5))


def schedule():
    output=[]
    for seed in SEEDS:
        jobs=[]
        for a,m,d in product(ARCHS2,WAYS,DRAWS):
            keep="main" if d==MAIN else "sensitivity" if a=="hybrid" and seed==SEEDS[0] else "extra"
            i=f"{a}-{m}-p25-d{d}-s{seed}"
            jobs.append(dict(id=i,seed=seed,arch=a,mode=m,draw=d,source=keep))
        random.Random(seed+35600).shuffle(jobs)
        output.extend(jobs)
    return output


def job_path(job):
    return (AUX if job["source"]=="extra" else OUT35)/"jobs"/job["id"]


def fields_path(job):
    return (OUT35 if job["source"]=="main" else AUX)/"fields"/job["id"]


def check_design(jobs):
    assert len({t["id"]for t in jobs})==len(jobs)==90
    assert sum(t["source"]=="extra"for t in jobs)==60
    assert sum(t["source"]=="main"for t in jobs)==18
    assert sum(t["source"]=="sensitivity"for t in jobs)==12
    dev=get(DATA/"index.json")
    master=dev["train"]
    validation_roles={e["doi"] for role in ("tune","heldout_metadata") for e in dev[role]}
    validation_roles|={r["doi"]for r in get(OUT/"hold/screen.json")["new"].values()}
    budget=get(OUT/"hold/review.json")["budgets"]
    fingerprints=set()
    for d in DRAWS:
        r=budget[str(d)]["25"]
        k=set(r["indices"])
        assert len(k)==len(r["indices"])==34
        papers=set(r["papers"])
        assert k=={i for i,v in enumerate(master)if v["doi"] in papers}
        assert not papers&validation_roles
        fingerprints.add(tuple(sorted(k)))
    assert len(fingerprints)==5
    return {str(k):budget[str(k)]["25"] for k in DRAWS}


def define():
    jobs=schedule()
    supports=check_design(jobs)
    ranking=OUT35/"fields/recommendation.json"
    base=[OUT35/"summary.json",ranking,OUT35/"fields/summary.json",OUT35/"design.json",OUT35/"comparison.json",
          OUT/"hold/review.json",OUT/"hold/lock.json",HERE/"v35/composition-plan.md",
          HERE/"v35/composition.py",HERE/"fieldwork.py"]
    signatures=signature(base)
    checked(get(OUT35/"design.json")["inputs"])
    assert not (HERE/"v37/freeze.json").exists() or (AUX/"complete.json").exists()
    doc=get(OUT35/"summary.json")
    assert len(doc["runs"])==254
    assert all((t["id"]in doc["runs"])==(t["source"]!="extra") for t in jobs)
    t=AUX/"design.json"
    info=dict(inputs=signatures,jobs=jobs,supports=supports)
    if t.exists():assert get(t)==info
    else:put(t,info)
    return jobs,digest(json.dumps(info,sort_keys=True).encode())


def run():
    jobs,token=define()
    from v35 import study as train
    from fieldwork import dev_fields,run_one
    from audit_runs import check_epoch
    train.LEDGER=AUX/"events.jsonl"  # process-local, isolated from the registered study
    class Supplement(train.Experiment):
        @property
        def path(self):return AUX/"jobs"/self.id
    table={}
    print("composition",token,len(jobs),now(),flush=True)
    for j in jobs:
        a,m,s,d=j["arch"],j["mode"],j["seed"],j["draw"]
        clazz=Supplement if j["source"]=="extra" else train.Experiment
        task=clazz(a,m,s,25,d)
        assert task.id==j["id"] and task.path==job_path(j)
        if task.dep:
            assert task.dep.mode=="mask" and task.dep.path.parent==OUT35/"jobs"
            assert train.validated(task.dep)["cfg"]["labels"]==0
        if j["source"]=="extra":train.safe_train(task,32)
        r=train.validated(task)
        check_epoch(r)
        assert r["epoch"]==32 and r["cfg"]==task.record()
        assert r["cfg"]["labels"]==34 and r["cfg"]["support"]==(280 if m=="teacher" else 0)
        table[task.id]=dict(**j,sha=r["sha256"],tile=r["dev"],train_s=r["train_seconds"])
    assert len(table)==90
    put(AUX/"training.json",dict(token=token,rows=table))
    dev=dev_fields()
    for i,j in enumerate(jobs):
        root=fields_path(j)
        if j["source"]=="main":
            row=get(root/"summary.json")
        else:
            row=run_one(job_path(j),root,dev,token,device="cuda")
        meta=table[j["id"]]
        assert row["model"]==meta["sha"] and row["cut"]==meta["tile"]["cut"]
        checked(row["files"])
        meta["full"]=row["results"]["primary"]["macro"]
        print("dev",i+1,j["id"],round(meta["full"]["f1"],4),flush=True)
    checked(get(AUX/"design.json")["inputs"])
    put(AUX/"complete.json",dict(token=token,ended=now(),rows=table))
    print("Balanced 25% comparison complete",len(table),flush=True)


if __name__=="__main__":
    if "--check" in sys.argv:
        tasks=schedule()
        groups=check_design(tasks)
        print("90 balanced jobs, 60 extra, no training. Training text sources per draw:",[len(r["papers"])for r in groups.values()])
    else:run()
