"""Independent arithmetic and lineage checks. No new inference, no held-out data."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from common import *
from statistics import fmean,stdev
from itertools import chain
from collections import defaultdict
import numpy as np

D=OUT/"v34"


def recompute(items):
    groups=defaultdict(list)
    for f in items:groups[f["doi"]].append(f["counts"])
    scores=[]
    for r in groups.values():
        ph,p,th,t,_,_,_,_=np.asarray(r).sum(axis=0)
        precision=ph/p if p else float(t==0)
        recall=th/t if t else float(p==0)
        scores.append(float(2*precision*recall/(precision+recall)) if precision+recall else 0.)
    return fmean(scores)


def main():
    fields=get(D/"fields/summary.json")
    final=get(D/"summary.json")
    profiles=get(D/"profiles/summary.json")
    rows=final["rows"]
    checked(fields["meta"])
    checked(profiles["inputs"])
    checked(get(D/"design.json")["files"])
    runs=[get(p) for p in sorted(D.glob("*/run.json"))]
    assert len(runs)==34
    assert sum(r["epoch"]==32 for r in runs)==27
    scores=0
    for r in runs:
        ident=r["cfg"]["id"]
        path=D/ident
        assert sha(path/"model.pt")==r["sha256"]
        assert len(r["loss"])==r["epoch"] and np.isfinite(r["loss"]).all()
        if r["epoch"]<32:continue
        z=get(D/"fields"/ident/"dev.json")
        assert r["sha256"]==z["spec"]["model"]
        checked(z["files"])
        for k,x in z["records"].items():
            assert len(x["fields"])==4 and sum(q["tiles"] for q in x["fields"])==24
            assert abs(recompute(x["fields"])-fields["per_run"][ident][k]["f1"])<1.e-10
            scores+=1
    for a,g in rows.items():
        assert [get(D/i/"run.json")["cfg"]["seed"] for i in g["ids"]]==list(SEEDS)
        assert g["ids"][0] in profiles["profiles"]
        f1=[get(D/i/"run.json")["dev"]["f1"] for i in g["ids"]]
        assert abs(fmean(f1)-g["mean"]["f1"])<1e-10
        assert abs(stdev(f1)-g["sd"]["f1"])<1e-10
        assert f"{fmean(f1)*100:.2f} ± {stdev(f1)*100:.2f}" in read(HERE/"v34/RESULTS.md")
    assert len(profiles["processes"])==16
    for k,p in profiles["processes"].items():
        assert sha(D/"profiles"/(k+".json"))==p["metrics"]
        assert sha(D/"profiles"/(k+".npz"))==p["outputs"]
    print("verified",len(runs),"runs",scores,"development scores",16,"profiles")
    put(D/"verification.json",dict(at=now(),runs=len(runs),scores=scores,profiles=16,
        files=signature([D/"summary.json",D/"matched.json",D/"fields/summary.json",
                         D/"profiles/summary.json",HERE/"v34/RESULTS.md",HERE/"v34/verify.py"])))


if __name__=="__main__":main()
