"""Matched 32-epoch comparison at the declared common rate. No re-ranking."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v34.architecture import *

def main():
    design=get(D/"summary.json")
    checked(get(D/"design.json")["files"])
    rates=get(D/"rates.json")
    assert {a for a in ARCHS if rates[a]!=0}=={"resnet"}
    plan=signature([HERE/"v34/common_rate.py",HERE/"v34/field-plan.md",D/"summary.json"])
    work=[(a,0,seed,32) for a in ARCHS for seed in SEEDS if rates[a]!=0]
    run_block(work,7,pack(np.load(DATA/"train.npy")),np.load(DATA/"tune.npy"))
    info={}
    for a in ARCHS:
        records=[]
        for seed in SEEDS:
            row=get(paths(a,0,seed)/"run.json")
            assert row["epoch"]==32 and row["cfg"]["lr"]==.0006
            common=next(x for x in row["history"][-1]["options"] if x["cut"]==.30)
            records.append(dict(id=row["cfg"]["id"],seed=seed,dev=common,tuned=row["dev"]))
        info[a]=records
    put(D/"matched.json",dict(inputs=plan,rows=info))
    print("common rates completed",len(info)*3)


if __name__=="__main__":main()
