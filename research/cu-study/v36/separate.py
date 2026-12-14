"""Fixed decoders. No per-field thresholds or use of truth in inference."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v36.multi import *
from grain_links import _cores,_contacts
from cu_affinity import group_regions,complete,load_cost
from functools import lru_cache
from score import grow
from bench import limits,score_sim,aggregate_sim
from size_scores import compute,summarize
from tiny import trace_tiny,combine
from time import perf_counter
from statistics import mean,median


@lru_cache(1)
def parameters():
    p=S33/"synth-fit/linksB/parameters.json"
    assert sha(p)==get(OUT/"history/contacts/linksB.json")["inputs"][p.as_posix()]
    return load_cost(get(p))


def options(tag,seed):
    cases=["wall"]
    if tag in LINK:cases.extend(["rules","B2"])
    if tag=="T":cases.append("protect")
    if tag in ("T","G") and seed==SEEDS[0]:cases.append("blend")
    return cases


def split_graph(roi,p,plain=False):
    if p.shape!=(8,*roi.shape)or np.min(p)<0 or np.max(p)>1 or not np.isfinite(p).all():
        raise ValueError("Expected eight probability maps")
    prior=roi.astype(np.uint32)
    init=_cores(prior,p,core=.05,singleton=.36)
    contacts=_contacts(init,prior,p)
    if plain:return complete(group_regions(init,contacts),roi)
    return complete(group_regions(init,contacts,parameters(),cutoff=.4,balance=.4,prior=.5),roi)


def support_tiny(p,t):
    """Support a split only for asymmetric tiny membership. No per-image tuning."""
    enhanced=p.copy()
    for dim in (0,1):
        a,b=(np.s_[:,:-1],np.s_[:,1:]) if dim==0 else (np.s_[:-1,:],np.s_[1:,:])
        enhanced[dim][a]=np.maximum(enhanced[dim][a],.5*np.abs(t[a]-t[b]))
    return enhanced


def segment(q,roi,choice,original=None):
    if choice=="wall":return grow(q[8],roi,.30)
    if choice=="protect":return split_graph(roi,support_tiny(q[:8],q[12]))
    if choice=="blend":
        if original is None:raise ValueError("Missing anchor")
        return split_graph(roi,.5*q[:8]+.5*original)
    if choice not in ("B2","rules"):raise KeyError(choice)
    return split_graph(roi,q[:8],choice=="rules")


def risk(rank,err,fraction=.10):
    """Recall of errors in the top fraction with exact tie mass and explicit denominator."""
    if rank.ndim!=1 or err.shape!=rank.shape or not rank.size or not np.isfinite(rank).all():
        raise ValueError("Expect aligned nonempty vectors")
    n=rank.size
    amount=n*fraction
    k=int(np.ceil(amount))
    t=np.partition(rank,n-k)[n-k]
    full=rank>t
    tie=(rank==t)
    ratio=(amount-np.sum(full))/np.sum(tie)
    assert -1e-10<=ratio<=1+1e-10
    count=float(np.sum(err[full])+ratio*np.sum(err[tie]))
    return dict(n=int(n),wrong=int(err.sum()),area=float(amount),hit=count,threshold=float(t))


def assess_error(q,tag,case):
    """Evaluate the error head only after predictions are fixed. Paired wall target on valid bonds."""
    v=case["valid"]
    z=create(case["raw"],case["truth"].astype(np.uint16),v,case["weak"],case["area"],limits()[0])
    assert int(case["truth"].max())<=65535
    y=z[2,v].astype(bool)
    p=q[8][v]
    err=(p>=.5)!=y
    values=dict(ambiguous=risk(-np.abs(p-.5),err))
    if 11 in HEADS[tag]:
        values.update(predicted=risk(q[11][v],err))
    return values


def risk_summary(items):
    risk_out={}
    for a in items[0]:
        n,w,h=[sum(t[a][k]for t in items)for k in ("n","wrong","hit")]
        coverage=sum(t[a]["area"]for t in items)
        assert abs(coverage-.10*n)<1.e-6
        risk_out[a]=dict(n=n,wrong=w,hit=h,review=coverage,precision=h/coverage,error_rate=w/n,
                        capture=h/w if w else None,remaining=(w-h)/(n-coverage))
    return risk_out


def measure_label(r,y):
    assert y.shape==r["roi"].shape and y.dtype==np.uint32 and np.array_equal(y>0,r["roi"])
    z=score_sim(r,y)
    z["bins"]=compute(r,y,limits(),z["info"])
    z["tiny"]=trace_tiny(r,y,limits(),z["info"])
    return z


def statistics_for(rows):
    result=aggregate_sim(rows)
    result["tiny_audit"]=combine([x["tiny"]for x in rows])
    result["size"]=summarize([x["bins"]for x in rows])
    assert result["scores"]["tiny"]==result["tiny_audit"]["all"]["recall"]
    assert all(result["scores"][b]==v["recall"]for b,v in result["size"]["bins"].items())
    return result


def check():
    out=risk(np.array([1,1,2,2,1.]),np.array([0,1,1,0,1],bool))
    assert out["hit"]==.25 and out["wrong"]==3 and out["area"]==.5
    z=risk(np.ones(7),np.array([True]*4+[False]*3))
    assert abs(z["hit"]-.4)<1.e-12
    q=np.zeros((13,19,27),"f")
    q[12,:,10:]=.8
    p=support_tiny(q[:8],q[12])
    assert np.allclose(p[0,:,9],.4) and np.count_nonzero(p)==19 and not q[:8].any()
    r=np.zeros((19,27),bool)
    r[2:-2,1:-1]=True
    for choice in options("T",SEEDS[0]):
        y=segment(q,r,choice,q[:8])
        assert (y>0).sum()==r.sum()and not y[~r].any()
    print("Ties, disjoint support and all five decoders passed",flush=True)


if __name__=="__main__":check()
