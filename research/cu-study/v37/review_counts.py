"""Independent integer reference-count check for local supplementary photographs. No inference."""
from pathlib import Path
import sys,os
os.environ["CUDA_VISIBLE_DEVICES"]="-1"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37.registry import *
from collections import defaultdict
from statistics import mean

H=OUT/"hold"
R=D/"contexts"
SCOPES=("unseen-sources","known-source")


def outline(y):
    e=np.zeros(y.shape,bool)
    good=y>0
    e[0:-1]|=good[1:]&good[:-1]&np.not_equal(y[1:],y[:-1])
    e[:,0:-1]|=good[:,1:]&good[:,:-1]&np.not_equal(y[:,1:],y[:,:-1])
    return e


def near(x):
    h,w=x.shape
    a=np.pad(x,2)
    v=np.zeros_like(x)
    for dy,dx in ((0,-2),(0,-1),(0,0),(0,1),(0,2),(-1,-1),(-1,0),(-1,1),(1,-1),(1,0),(1,1),(-2,0),(2,0)):
        v|=a[2+dy:2+dy+h,2+dx:2+dx+w]
    return v


def totals(y,f):
    v=f["valid"]
    m=f["core"]
    z=f["weak"]
    a=outline(y)&v
    b=f["truth"]&v
    ab=near(b)&m&a
    ba=near(a)&m&b
    return [int(x.sum())for x in (ab,a&m,ba,b&m,z&ba,z&b&m,v&m,m)]


def rates(c):
    ph,p,rh,r,wh,w,v,area=c
    pre=ph/p if p else int(r==0)
    rec=rh/r if r else int(p==0)
    return dict(f1=2*pre*rec/(pre+rec)if pre+rec else 0.,precision=pre,recall=rec,weak_recall=wh/w if w else None)


def run(first=False):
    _,token=locked()
    meta=get(H/"package.json")
    final=None if first else get(R/"assessed.json")
    evidence={}
    checked(meta["references"])
    for t in ("cu33","v36")if first else METHODS:
        p=R/"external"/t
        record=get(p/"summary.json")
        assert record["spec"]["token"]==token
        checked(record["files"])
        c_by=defaultdict(list)
        rows={}
        for k,q in meta["manifest"].items():
            if q["group"]not in SCOPES:continue
            with np.load(p/(k+".npz"),allow_pickle=False)as u:y=u["labels"]
            proof=H/"references"/(k+".npz")
            verify(proof)
            with np.load(proof,allow_pickle=False)as f:nums=totals(y,f)
            c_by[(q["group"],q["doi"])].append(nums)
            rows[k]=nums
        scores={}
        for group in SCOPES:
            by={l:rates([sum(c)for c in zip(*qty,strict=True)])for (s,l),qty in c_by.items()if s==group}
            assert len(by)==(3 if group==SCOPES[0]else 1)
            macro={k:mean(r[k]for r in by.values()if r[k]is not None)for k in next(iter(by.values()))}
            scores[group]=dict(macro=macro,by_paper=by)
            if final:
                ref=final["results"][t]["lines"][group]
                for k,v in macro.items():assert abs(v-ref["macro"][k])<1e-11
                for item in ref["fields"]:assert rows[item["key"]]==item["counts"]
        evidence[t]=dict(fields=rows,scores=scores)
        print(t,[{k:round(x*100,3)for k,x in q["macro"].items()}for q in scores.values()],flush=True)
    if first:
        for group in SCOPES:
            print(group,{d:round((q["f1"]-evidence["cu33"]["scores"][group]["by_paper"][d]["f1"])*100,3)for d,q in evidence["v36"]["scores"][group]["by_paper"].items()})
        return
    assert final["token"]==token
    put(R/"recount.json",dict(token=token,recomputed=evidence,inputs=signature([R/"assessed.json",Path(__file__).resolve()])))
    print("verified 96 field counts using explicit offsets",flush=True)


if __name__=="__main__":run("--primary" in sys.argv)
