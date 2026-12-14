"""Second reconstruction of paired real-photo measures from integer counts. DOI, not tile, is a block."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37.registry import *
from statistics import mean,stdev
from collections import defaultdict
from functools import lru_cache
from math import isclose
from tables import fmt,pct,delta,spread,table,save
from audit_runs import save_csv,close

CORE=("f1","precision","recall","weak_recall","unique")
MET=(*CORE,"strong_recall","f1_1","distance_px","p95_distance_px")
NAMES_REAL={"r3":"초기 R3","cu31":"0.4.31","cu32":"0.4.32","photo":"0.4.32 사진용","cu33":"0.4.33",
    "V":"V 단독","v36":"V 보강","v35":"임시 라벨 결합","ds":"DS U-Net","resnet":"ResNet34 U-Net",
    "hybrid":"Hybrid","segformer":"SegFormer 계열","ssl":"DS 복원 후 지도","pseudo":"Hybrid 임시 라벨"}
LABELS={"f1":"경계 F1","f1_1":"경계 F1 1 px","precision":"정밀도","recall":"재현율",
        "weak_recall":"약경계","strong_recall":"강경계","unique":"일대일","distance_px":"평균 거리 px",
        "p95_distance_px":"95백분위 거리 px"}
REG=D/"regression"
IDX=REG/"index"


def prf(c):
    a,b,d,e=c[:4]
    pre=a/b if b else float(not e)
    rec=d/e if e else float(not b)
    return dict(precision=pre,recall=rec,f1=2*pre*rec/(pre+rec)if pre+rec else 0.)


def derive(rows):
    c=[sum(t)for t in zip(*(r["counts"] for r in rows),strict=True)]
    ph,p,rh,r,wh,w,v,a=c
    assert 0<=ph<=p<=v<=a and 0<=wh<=rh<=r<=v and wh<=w<=r
    assert all(0<=q["unique"]<=1 for q in rows)
    out=dict(**prf(c),weak_recall=wh/w if w else None,unique=mean(q["unique"]for q in rows))
    if "counts1"in rows[0]:
        s=[sum(t)for t in zip(*(r["counts1"]for r in rows),strict=True)]
        assert s[1]==p and s[3]==r and s[0]<=ph and s[2]<=rh
        out.update(f1_1=prf(s)["f1"],strong_recall=(rh-wh)/(r-w)if r>w else None)
        for k in ("distance_px","p95_distance_px"):
            z=[t[k]for t in rows if t[k]is not None]
            out[k]=mean(z)if z else None
    return out


def recompute(result,expected=None):
    rows=result["fields"]
    if expected is not None:assert len(rows)==expected
    assert len({q["key"] for q in rows})==len(rows)
    groups=defaultdict(list)
    for r in rows:
        for k,v in derive([r]).items():
            if k!="strong_recall":close(v,r[k])
        groups[r["doi"]].append(r)
    assert set(groups)==set(result["papers"])
    paper={d:derive(v)for d,v in groups.items()}
    for k,g in paper.items():
        for j,x in g.items():close(x,result["papers"][k][j])
    macro={}
    for k in next(iter(paper.values())):
        z=[v[k] for v in paper.values()if v[k]is not None]
        macro[k]=mean(z)if z else None
    macro["unique"]=mean(r["unique"]for r in rows)
    macro["quality"]=(2*macro["f1"]+(macro["weak_recall"]or 0)+macro["unique"])/4
    for k,v in macro.items():close(v,result["macro"][k])
    return macro


def aligned(results):
    ordered=None
    for r in results:
        terms=[(f["key"],f["doi"],*(f["counts"][j]for j in (3,5,6,7)))for f in r["fields"]]
        if ordered is None:ordered=terms
        assert terms==ordered
    return ordered


def blocks(results,k):
    if isinstance(results,dict):results=[results]
    terms=aligned(results)
    doi=sorted({t[1]for t in terms})
    vals=[]
    for name in doi:
        x=[r["papers"][name][k]for r in results]
        vals.append(mean(x)if None not in x else np.nan)
    weight=[sum(f[1]==name for f in terms)if k=="unique"else 1 for name in doi]
    return doi,np.array(vals,"d"),np.array(weight,"d")


@lru_cache(32)
def resample(n):
    return np.random.default_rng(370041).integers(n,size=(10000,n),dtype=np.int32)


def paired(real,old,k="f1"):
    a=[real]if isinstance(real,dict)else real
    b=[old]if isinstance(old,dict)else old
    aligned([*a,*b])
    ids,x,w=blocks(a,k)
    ids2,y,q=blocks(b,k)
    assert ids==ids2 and np.array_equal(w,q)
    ok=np.isfinite(x)&np.isfinite(y)
    n=int(ok.sum())
    info=dict(papers=len(ids),used=n,removed=len(ids)-n)
    if n==0:return dict(info,value=None,reference=None,delta=None,ci=[None,None],range=[None,None],loo=[],by_paper={})
    x,y,w=x[ok],y[ok],w[ok]
    desc=[d for i,d in enumerate(ids) if ok[i]]
    ids_boot=resample(n)
    def draw(v):
        wv=v*w
        return float(wv.sum()/w.sum()),wv[ids_boot].sum(1)/w[ids_boot].sum(1)
    now0,z=draw(x)
    ref,b0=draw(y)
    if not info["removed"]:
        close(now0,mean(r["macro"][k]for r in a));close(ref,mean(r["macro"][k]for r in b))
    ci=lambda v:np.quantile(v,[.025,.975]).tolist()if n>=2 else [None,None]
    omit=[float(np.delete((x-y)*w,i).sum()/np.delete(w,i).sum())for i in range(n)]if n>1 else []
    return dict(info,value=now0,reference=ref,delta=now0-ref,ci=ci(z-b0),range=ci(z),
          by_paper={d:float(u) for d,u in zip(desc,x-y)},loo=omit)


def pairset(real,base,keys=MET):
    return {k:paired(real,base,k)for k in keys}


def delta_ci(pair,k="f1"):
    f=100 if not k.endswith("_px")else 1
    tag=lambda x:"—"if x is None else f"{x*f:+.2f}"
    return tag(pair["delta"])+(f" [{tag(pair['ci'][0])}, {tag(pair['ci'][1])}]"if pair["ci"][0]is not None else "")


def describe_group(values,keys=MET):
    result={}
    for k in keys:
        scores=[s["macro"][k]for s in values if s["macro"][k]is not None]
        result[k]=dict(n=len(scores),mean=mean(scores)if scores else None,sd=stdev(scores)if len(scores)>1 else None)
    return result


def display(value,k):
    return fmt(value,scale=(1 if k.endswith("_px") else 100))


def old():
    p=get(REG/"reference.json")
    assert p["token"]==sha(LOCK)
    return p["scores"]


def view(tag,s=FIRST):
    if tag in OLD_TAGS:return old()[tag]
    if tag==AUX:ident=SINGLE["pseudo"][1];c="mix"
    elif tag==CANDIDATE:ident=f"photo-V-s{s}";c="add"
    else:
        ident=SINGLE[tag][1].rsplit("-s",1)[0]+f"-s{s}"
        c="primary"
    return get(IDX/(ident+".json"))["results"][c]


def verify_contrasts():
    ref=old()
    for name,z in ref.items():
        recompute(z,14)
        pairs=pairset(z,ref["cu33"])
        print(name,delta_ci(pairs["f1"]),flush=True)
    z=paired([ref["cu33"]]*3,ref["cu33"])
    assert z["ci"]==[0.,0.] and z["delta"]==0. and not any(z["loo"])
    v=paired(ref["r3"],ref["cu33"])
    q=paired(ref["cu33"],ref["r3"])
    assert np.allclose(np.negative(v["ci"])[::-1],q["ci"])
    print("Real scoring independently reconstructed",flush=True)

if __name__=="__main__":verify_contrasts()
