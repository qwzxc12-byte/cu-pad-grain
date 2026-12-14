"""Common synthetic and paper-level measures with numerator-aware paired intervals."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parent))
from common import *
from domain import edges
from audit_grain_contacts import contact_table,summarize_contacts
from collections import Counter,defaultdict
from scipy import ndimage as ndi
from statistics import fmean
from functools import lru_cache
import metrology as mt
import grain_nn as nn
import numpy as np
import cv2

SIM_START=dict(original=3261000,second=3361000,fresh=3761000)
OLD_NAMES=("r3","cu31","cu32","cu33")
HEADLINE=("final_f1","final_f1_1px","boundary_precision_2px","boundary_recall_2px","unique_f1",
          "final_weak_recall","strong_recall","distance_px","p95_distance_px","instance_f1_50","count_error","size_error")


def support(name):
    if name=="tune":
        return mt.TUNE,range(740000,740018)
    if name not in SIM_START:raise KeyError(name)
    if name=="fresh":
        if not (HERE/"v37/freeze.json").is_file():raise ValueError("Freeze candidate list first")
        root=OUT/"v37/fresh"
    else:root=OLD/name
    return root,range(SIM_START[name],SIM_START[name]+108)


def sim_case(folder,seed,contrast=False):
    key=f"synthetic-{seed}"
    path=Path(folder)/key
    meta=get(path/"sample.json")
    if "seed" in meta:assert meta["seed"]==seed
    sx,sy=mt.scales(meta)
    raw=nn.read_gray(path/"image.pgm")
    roi,valid,truth=nn.labeled_region(dict(path=path,id=key))
    weak=nn.optional_mask(path/"weak.pgm",raw.shape)
    assert raw.shape==roi.shape==valid.shape==truth.shape==weak.shape
    result=dict(id=key,die=key,path=path,raw=raw,roi=roi,valid=valid,truth=truth,weak=weak,
             sx=sx,sy=sy,area=sx*sy,case=[meta.get(k,"") for k in ["preset","look","layout","case"]])
    if contrast:
        source=(OLD if 3261000<=seed<=3361107 else OUT/"v37")/"prepared"/key/"contrast.pgm"
        result["contrast"]=nn.read_gray(source)
        assert result["contrast"].shape==raw.shape
    return result


def sim_set(name,contrast=False):
    folder,seeds=support(name)
    for seed in seeds:yield sim_case(folder,seed,contrast)


def distances(edge,target,weak):
    pr=nn.distances(edge)
    gt=nn.distances(target)
    strong=target&~weak
    q=dict(strong_hits=int(((pr<=2)&strong).sum()),strong_n=int(strong.sum()))
    q["strong_recall"]=mt.ratio(q["strong_hits"],q["strong_n"])
    if edge.any() and target.any():
        d=np.concatenate([pr[target],gt[edge]])
        q.update(distance_px=float(np.mean(d)),p95_distance_px=float(np.percentile(d,95)))
    else:q.update(distance_px=None,p95_distance_px=None)
    return q


@lru_cache(1)
def limits():
    z=get(OUT/"size-limits.json")
    checked(z["sources"])
    return z["limits_nm"]


def score_sim(r,y,detail=True):
    assert y.shape==r["raw"].shape and y.dtype.kind in "iu" and int(y.min())>=0
    t,v,w=r["truth"],r["valid"],r["weak"]
    o=nn.grain_overlap(y,t,v)
    main=nn.region_metrics(y,t,v,r["area"],weak=w,overlap=o)
    main["final_f1"]=main["boundary_f1_2px"]
    cuts=limits()
    main["size_recall"]=nn.size_counts(o,r["area"],(cuts[0],cuts[-1]))
    p=edges(y)&v
    gt=edges(t)&v
    main["unique_f1"]=nn.strict_boundary_f1(p,gt)
    main.update(distances(p,gt,w))
    row=dict(id=r["id"],die=r["die"],case=r["case"],metrics=main)
    if detail:
        info=mt.instance_detail(t,y,v,r["raw"],r["sx"],r["sy"],cuts,o)
        assert abs(info["instance_f1"]-main["instance_f1_50"])<1.e-12
        for a,b in [("d50_nm","size_error"),("count","count_error")]:
            if main[b] is None:assert info["errors"][a] is None
            else:assert abs(info["errors"][a]-main[b])<1.e-10
        assert info["bins"]["tiny"]["tp"]==main["size_recall"]["small"]["matched"]
        row.update(info=info,contacts=summarize_contacts(contact_table(t,y,v,w)))
    return row


def by_case(rows):
    groups=defaultdict(list)
    for item in rows:
        for k,v in zip(["preset","look","layout","case"],item["case"],strict=True):
            groups[k+" / "+v].append(item)
    return {k:dict(n=len(v),**{m:mt.mean([r["metrics"][m] for r in v if r["metrics"][m] is not None])
                              for m in HEADLINE}) for k,v in groups.items()}


def aggregate_sim(rows):
    assert len({v["id"] for v in rows})==len({v["die"] for v in rows})==len(rows)
    scores={}
    missing={}
    for k in HEADLINE:
        vals=[r["metrics"][k] for r in rows if r["metrics"][k] is not None]
        scores[k]=mt.mean(vals)
        missing[k]=len(rows)-len(vals)
    m=nn.summarize(rows)
    if all("info" in x for x in rows):
        full=mt.summary([x["info"] for x in rows])
        cts={k:dict(sum((Counter(x["contacts"][k]) for x in rows),Counter())) for k in rows[0]["contacts"]}
        for k in cts:
            for name in rows[0]["contacts"][k]:cts[k].setdefault(name,0)
        for k in ("merge_excess","split_excess"):scores[k]=full["rates"][k+"_rate"]
        for k in mt.BANDS:scores[k]=full["bins"][k]["recall"]
        for k in ["ap","ap50","pq","ari","vi","matched_iou","wasserstein_nm"]:
            scores[k]=full[k]["mean"]
        for k in ["count","mean_nm","d10_nm","d50_nm","d90_nm","aspect","circularity","weighted_nm","boundary_nm"]:
            scores["err_"+k]=full["errors"][k]["mean"]
        for k in ["all","weak","tiny_neighbor"]:
            scores[k+"_merge"]=mt.ratio(cts[k]["collapsed"],cts[k]["n"])
        more=dict(instances=full,contacts=cts)
    else:more={}
    for k in ("final_f1","instance_f1_50","count_error","size_error"):
        if scores[k] is not None:assert abs(scores[k]-m[k])<1.e-10
    return dict(n=len(rows),scores=scores,missing=missing,case=by_case(rows),legacy=m,**more)


def array(v):
    return np.array([x if x is not None else np.nan for x in v],np.float64)


def samples(rows,key):
    if key in HEADLINE:return array([r["metrics"][key] for r in rows]),None
    if key in ["merge_excess","split_excess"]:
        return array([r["info"][key] for r in rows]),array([r["info"]["n"] for r in rows])
    if key in mt.BANDS:
        return array([r["info"]["bins"][key]["tp"] for r in rows]),array([r["info"]["bins"][key]["n"] for r in rows])
    if key.startswith("err_"):return array([r["info"]["errors"][key[4:]] for r in rows]),None
    if key.endswith("_merge") and key!="vi_merge":
        values=[r["contacts"][key[:-6]] for r in rows]
        return array([x["collapsed"] for x in values]),array([x["n"] for x in values])
    return array([r["info"][key] for r in rows]),None


def percentile(a):
    present=a[np.isfinite(a)]
    return np.percentile(present,[2.5,97.5]).tolist() if len(present) else [None,None]


def paired(a,b,den_a=None,den_b=None,n=10000,seed=370041):
    a=np.asarray(a,float)
    b=np.asarray(b,float)
    if a.ndim!=1 or a.shape!=b.shape:raise ValueError("Need ordered observations")
    if (den_a is None)!=(den_b is None):raise ValueError("Missing denominator")
    mask=np.isfinite(a)&np.isfinite(b)
    if den_a is not None:
        den_a=np.asarray(den_a,float)
        den_b=np.asarray(den_b,float)
        if den_a.shape!=a.shape or den_b.shape!=b.shape:raise ValueError("Missing weights")
        mask&=np.isfinite(den_a)&np.isfinite(den_b)
    else:den_a=den_b=np.ones_like(a)
    if not mask.any() or min(den_a[mask].sum(),den_b[mask].sum())==0:
        return dict(n=0,missing=len(a),value=None,base=None,diff=None,ci=[None,None],diff_ci=[None,None])
    count=int(mask.sum())
    idx=np.random.default_rng(seed).integers(count,size=(n,count),dtype=np.int32)
    def draw(y,w):
        y,w=y[mask],w[mask]
        x=y[idx].sum(1)
        z=w[idx].sum(1)
        vals=np.divide(x,z,out=np.full(n,np.nan),where=z>0)
        return float(y.sum()/w.sum()),vals
    current,nowv=draw(a,den_a)
    source,refv=draw(b,den_b)
    return dict(n=count,missing=int((~mask).sum()),value=current,base=source,diff=current-source,ci=percentile(nowv),
                diff_ci=percentile(nowv-refv),valid_draws=int((np.isfinite(nowv)&np.isfinite(refv)).sum()))


def compare_sim(cur,base,metrics=None):
    assert [r["die"] for r in cur]==[r["die"] for r in base]
    assert len({r["die"] for r in cur})==len(cur)
    ks=metrics or [*HEADLINE,"merge_excess","split_excess",*mt.BANDS,"pq","ap50","ap","vi","ari",
                   "weak_merge","all_merge","tiny_neighbor_merge","err_d10_nm","err_d90_nm","wasserstein_nm"]
    d={}
    for k in ks:
        a,x=samples(cur,k)
        b,y=samples(base,k)
        d[k]=paired(a,b,x,y)
    return d


def archive(folder,method):
    path=OLD/folder/method
    old=get(path/"result.json")
    records=[]
    for case,original in zip(sim_set(folder),old["rows"],strict=True):
        assert case["id"]==original["id"]==original["die"]
        with np.load(path/(case["id"]+".npz"),allow_pickle=False) as z:
            assert str(z["model"])==old["sha256"]
            pred=z["labels"]
        row=score_sim(case,pred)
        assert row["contacts"]==original["contacts"]
        for k,v in original["metrics"].items():
            value=row["metrics"][k]
            if isinstance(v,float):assert abs(v-value)<1.e-12
            else:assert value==v,(case["id"],k)
        row["trace"]=original["route"]
        records.append(row)
    return records


def audit():
    cv2.setNumThreads(1)
    report=get(OLD/"summary.json")
    folder=OUT/"history/synthetic"
    inputs=signature([HERE/f for f in ("bench.py","domain.py","metrology.py","METRICS.md")]+
                     [OLD/"summary.json",OUT/"size-limits.json",TOOLS/"grain_nn.py",TOOLS/"audit_grain_contacts.py"])
    for group in ("original","second"):
        for name in OLD_NAMES:
            target=folder/group/(name+".json")
            if target.exists():
                assert get(target)["inputs"]==inputs
                continue
            result=archive(group,name)
            combined=aggregate_sim(result)
            for k,item in report[group]["measures"].items():
                if k in ("small","middle","large"):
                    found=combined["legacy"]["size_recall"][k]
                    if isinstance(found,dict):found=found["recall"]
                else:found=combined["scores"][k]
                assert abs(found-item[name]["value"])<1.e-10,(k,found,item[name]["value"])
            put(target,dict(inputs=inputs,rows=result,summary=combined))
            print(group,name,len(result),round(combined["scores"]["final_f1"],4),round(combined["scores"]["pq"],4),flush=True)


if __name__=="__main__":audit()
