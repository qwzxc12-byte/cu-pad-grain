"""Read-only second computation of the 34/35 run ledger, paper weighting and validation opportunities."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parent))
from common import *
from statistics import mean,stdev,median
from collections import Counter,defaultdict
from itertools import product
from math import isclose,isfinite
import csv

METRICS=("precision","recall","f1","weak_recall","unique","quality")
B=(10,25,50,75,100)
A=("ds","hybrid")
M=("supervised","teacher","ssl")
DEV=get(DATA/"index.json")["tune"]
DOIS=sorted({x["doi"]for x in DEV})
assert len(DOIS)==2


def close(a,b):
    if a is None or b is None:assert a is b
    else:assert isclose(a,b,abs_tol=1e-11,rel_tol=0.),(a,b)


def check_macro(report):
    fields=report["fields"]
    assert len(fields)==4 and len({v['key']for v in fields})==4
    assert set(report["papers"])==set(DOIS)=={v["doi"]for v in fields}
    def derive(rows):
        sums=[sum(col)for col in zip(*(r["counts"]for r in rows),strict=True)]
        ph,p,rh,r,wh,w,valid,total=sums
        assert 0<=ph<=p<=valid<=total and 0<=wh<=rh<=r<=valid and wh<=w<=r
        pre=ph/p if p else float(not r)
        rec=rh/r if r else float(not p)
        return dict(precision=pre,recall=rec,f1=2*pre*rec/(pre+rec) if (pre+rec) else 0.,
                    weak_recall=wh/w if w else None,unique=mean(x["unique"]for x in rows))
    for fld in fields:
        for k,t in derive([fld]).items():close(t,fld[k])
    papers={doi:derive([x for x in fields if x["doi"]==doi])for doi in DOIS}
    for doi,u in papers.items():
        for k,t in u.items():close(t,report["papers"][doi][k])
    macro={k:mean(r[k]for r in papers.values() if r[k] is not None) for k in next(iter(papers.values()))}
    macro["unique"]=mean(x["unique"]for x in fields)
    macro["quality"]=(2*macro["f1"]+macro["weak_recall"]+macro["unique"])/4
    for k,t in macro.items():close(t,report["macro"][k])
    return {**macro,**{f"doi{i+1}_f1":papers[d]["f1"]for i,d in enumerate(DOIS)}}


def check_epoch(r):
    c=r["cfg"]
    assert r["epoch"]==len(r["loss"]) and c["epochs"]==32 and c["batch"]==4
    assert r["epoch"] in (8,32) and datetime.fromisoformat(r["started"])<datetime.fromisoformat(r["ended"])
    assert [x["epoch"]for x in r["history"]]==list(range(8,r["epoch"]+1,8))
    for h in r["history"]:
        opts=h["options"]
        if c.get("mask_only",False):
            assert len(opts)==1 and opts[0]['cut'] is None and isfinite(opts[0]['mask_train_mae'])
            continue
        assert sorted(x["cut"]for x in opts)==[.18,.30,.42]
        for opt in opts:
            assert all(0<=opt[k]<=1 for k in METRICS)
            close(opt["quality"],(2*opt["f1"]+opt["weak_recall"]+opt["unique"])/4)
        assert opts==sorted(opts,key=lambda z:(-z["quality"],-z["precision"],z["cut"]))
    assert r["dev"]==r["history"][-1]["options"][0]


def eligible(cfg,exp):
    if exp==34:return cfg["labels"]==136
    assert cfg["deterministic"] and cfg["cublas"]==":4096:8"
    a=cfg["pct"]
    expected=0 if cfg["mode"] in ("mask","coco-mask","sim") else dict(zip(B,[14,34,68,102,136]))[a]
    if cfg["support"]:
        assert cfg["support"]==314-expected
    return cfg["labels"]==expected


def ledger(exp,partial=False,weights=False):
    parent=OUT/("v"+str(exp))
    folders=parent/"jobs" if exp==35 else parent
    design=get(parent/"design.json")
    fp=design["inputs" if exp==35 else "files"]
    checked(fp)
    rows=[]
    index=get(parent/'summary.json') if exp==35 and not partial else None
    evals=[]
    weights_checked=0
    jobs={p.parent.name:get(p)for p in sorted(folders.glob("*/run.json"))}
    for ident,r in jobs.items():
        folder=folders/ident
        c=r["cfg"]
        assert c["id"]==ident and eligible(c,exp)
        check_epoch(r)
        if exp==35:assert c["inputs"]==fp
        if c.get("parent"):
            origin=jobs[c["parent"]]
            assert origin["sha256"]==c["prior_hash"] and origin["epoch"]==32
            assert origin['cfg']['arch']==c["arch"] and origin['cfg']['seed']==c["seed"]
            if c['mode'] in ("pseudo","uncertain"):
                assert origin['cfg']['pct']==c['pct'] and origin['cfg']['draw']==c['draw']
                assert origin['cfg']['mode']=="supervised"
            elif c["mode"]=="simfine":assert origin["cfg"]["mode"]=="sim"
            else:assert origin["cfg"].get("mask_only")
        if weights:
            path=folder/"model.pt"
            assert path.stat().st_size==r["model_bytes"] and sha(path)==r["sha256"]
            weights_checked+=1
        item=dict(version="0.4."+str(exp),run=ident,arch=c["arch"],method=c.get("mode","supervised"),
                  epoch=r["epoch"],seed=c["seed"],lr=c["lr"],labels=c["labels"],
                  nominal_budget=c.get("pct",100),draw=c.get("draw",1),unlabelled=c.get("support",0),
                  init=c["init"],dependency=c.get("parent"),prior_sha=c.get("prior_hash"),
                  status=r["status"],start=r["started"],end=r["ended"],train_s=r["train_seconds"],
                  validation_s=r["validation_seconds"],params=r["params"],model_bytes=r["model_bytes"],
                  sha256=r["sha256"],gpu_alloc_mib=r["max_mib"],gpu_reserved_mib=r["max_reserved_mib"],
                  process_high_water_mib=r["process_peak_mib"],cut=r["dev"]["cut"],
                  masked_train_mae=r["dev"].get("mask_train_mae"),
                  **{"tile_"+k:r["dev"].get(k) for k in METRICS})
        d=parent/"fields"/ident/("dev.json" if exp==34 else "summary.json")
        if exp==35 and not partial:
            record=index["runs"][ident]
            assert record["sha256"]==item["sha256"]
        if d.is_file():
            info=get(d)
            assert (info["spec"]["model"]if exp==34 else info["model"])==r["sha256"]
            if weights:checked(info["files"])
            for condition,data in info["records" if exp==34 else "results"].items():
                vals=check_macro(data)
                evals.append(dict(version=item["version"],run=ident,method=item["method"],condition=condition,**vals))
                if condition in ("tuned","primary"):
                    item.update({"field_"+k:v for k,v in vals.items()})
        rows.append(item)
    if not partial:
        if exp==35:
            assert set(jobs)==set(index["runs"])
            use=set(get(parent/"fields/summary.json")["runs"])
            assert {r["run"]for r in evals}==use
            assert all(v["id"] in jobs for v in index["runs"].values())
            assert all(len([r for r in rows if r["arch"]==a and r["method"]==m and r["nominal_budget"]==b and r["draw"]==1 and r["epoch"]==32])==3 for a,b,m in product(A,B,M))
        else:
            assert len(jobs)==34 and sum(t["epoch"]==32 for t in rows)==27
            assert len(evals)==92
    return dict(exp=exp,rows=rows,evals=evals,weights_checked=weights_checked,validation_dois=DOIS)


def save_csv(path,rows):
    path.parent.mkdir(exist_ok=True,parents=True)
    cols=list(dict.fromkeys(key for row in rows for key in row))
    with path.open("w",encoding="utf-8-sig",newline="")as f:
        writer=csv.DictWriter(f,fieldnames=cols)
        writer.writeheader()
        writer.writerows(rows)
    with path.open(encoding="utf-8-sig",newline="")as f:
        for first,second in zip(rows,csv.DictReader(f),strict=True):
            for k,v in first.items():assert second[k]==('' if v is None else str(v))


def main():
    exp=int(sys.argv[1])
    assert exp in (34,35)
    part="--partial"in sys.argv
    obj=ledger(exp,part,"--weights"in sys.argv)
    print("Validated",exp,len(obj["rows"]),"training records,",len(obj["evals"]),"full-field comparisons,",obj["weights_checked"],"weights checked")
    if not part:
        for key in ("rows","evals"):save_csv(OUT/f"reports/0.4.{exp}-{key}.csv",obj[key])
        put(OUT/f"v{exp}/independent-records.json",obj)


if __name__=="__main__":main()
