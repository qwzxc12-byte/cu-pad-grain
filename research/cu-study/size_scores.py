"""Secondary ECD-stratified scores on verified physical instance maps. No selection function."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parent))
from common import *
from types import SimpleNamespace
from collections import defaultdict
import metrology as mt
import grain_nn as nn
import numpy as np
from scipy import sparse
from scipy.sparse.csgraph import maximum_bipartite_matching


ERR=("area","ecd","aspect","circularity")
ALT=("ari","vi","vi_merge","vi_split","ap","ap50","ap75")
TOTAL=("truth","pred","tp","pq_mass","match","valid","missing","cuts","in_merge","split","missed","iou_mass","best_mass","pred_detected")


def compute(field,y,limits,reference=None):
    v,t=field["valid"],field["truth"]
    if not (t[v]>0).all() or not v.any() or y.shape!=t.shape:raise ValueError("Complete ID reference required")
    o=nn.grain_overlap(y,t,v)
    tr=mt.geometry(t,v,o.truth_ids,field["sx"],field["sy"])
    pr=mt.geometry(y,v,o.pred_ids,field["sx"],field["sy"],field["raw"])
    return evaluate(o,tr,pr,limits,reference)


def evaluate(o,tr,pr,limits,reference=None):
    i,j=o.truth_index,o.pred_index
    hit=o.matched>=0
    pair=(o.matched[i]==j)
    assert (o.pred_ids[j[pair]]>0).all()
    valid=pr["keep"][j]
    iou=o.intersection/(o.truth_area[i]+o.pred_area[j]-o.intersection)
    iou[~valid]=0.
    best=np.zeros_like(o.truth_area,dtype=float)
    np.maximum.at(best,i,iou)
    a=mt.bands(tr["ecd"],limits)
    b=mt.bands(pr["ecd"],limits)
    assert tr["keep"].all() and ((a[i[pair]]>=0)&(b[j[pair]]>=0)).all()
    n=len(mt.BANDS)
    move=np.zeros((n,n),int)
    np.add.at(move,(a[i[pair]],b[j[pair]]),1)
    tt,pp=nn.significant_parts(o,include_contained=True)
    link=valid&(o.intersection>=4)&((10*o.intersection>=o.pred_area[j])|(o.intersection==o.truth_area[i]))
    merged=np.zeros(len(a),bool)
    merged[i[link&(pp[j]>=2)]]=True
    result={}
    for k,name in enumerate(mt.BANDS):
        ta=a==k
        pb=(b==k)&pr["keep"]
        use=ta[i]
        ok=use&pb[j]
        strict=ok&(iou>.5)
        match=ok&(iou>=.5)
        graph=sparse.csr_matrix((np.ones(int(match.sum()),bool),(i[match],j[match])),
                                shape=(len(a),len(b)))
        tp=int(np.count_nonzero(maximum_bipartite_matching(graph,perm_type="column")>=0))
        old=pair&use
        truth=int(ta.sum())
        pred=int(pb.sum())
        values=dict(truth=truth,pred=pred,tp=tp,pq_mass=2*float(iou[strict].sum()),match=int(old.sum()),
                    valid=int(o.intersection[use].sum()),missing=int(o.intersection[use&~valid].sum()),
                    cuts=int(tr["cut"][ta].sum()),in_merge=int(merged[ta].sum()),
                    split=int(np.sum(tt[ta]>=2)),missed=int((ta&~hit).sum()),
                    iou_mass=float(iou[old].sum()),best_mass=float(best[ta].sum()),pred_detected=int(move[:,k].sum()))
        if truth:
            local=SimpleNamespace(truth_index=i[use],pred_index=j[use],intersection=o.intersection[use],
                       truth_area=np.where(ta,o.truth_area,0),
                       pred_area=np.bincount(j[use],o.intersection[use],minlength=len(b)).astype(np.int64))
            assert local.pred_area.sum()==local.truth_area.sum()==values["valid"]
            values.update(mt.partition(local))
            vis=SimpleNamespace(pred_ids=np.where(pb,o.pred_ids,0),truth_ids=o.truth_ids[ta],pred_index=j,truth_index=i)
            ap=mt.ap_values(vis,pr["confidence"],pr["first"],np.where(ok,iou,0.))
            values.update({key:ap[key] for key in ("ap","ap50","ap75")})
        else:values.update({key:None for key in ALT})
        values["sum_errors"]={key:float(np.abs(pr[key][j[old]]/tr[key][i[old]]-1).sum()) for key in ERR}
        assert values["match"]==int(move[k].sum()) and values["tp"]<=min(truth,pred)
        if reference:
            r=reference["bins"][name]
            for x,z in [("truth","n"),("pred","npred"),("match","tp"),("pred_detected","pred_tp"),
              ("split","split"),("in_merge","in_merge"),("missed","missed"),("cuts","extreme_cuts"),
              ("iou_mass","matched_iou_sum"),("best_mass","best_iou_sum")]:
                assert abs(values[x]-r[z])<1e-8,(name,x,values[x],r[z])
        result[name]=values
    assert move.sum()==hit.sum()
    if reference:
        assert sum(r["valid"]for r in result.values())==reference["valid_px"]
        assert sum(r["missing"]for r in result.values())==reference["missing_px"]
        assert sum(r["truth"]for r in result.values())==reference["n"]
    return dict(bins=result,movement=move.tolist())


def summarize(rows):
    bysize={}
    ratio=mt.ratio
    for name in mt.BANDS:
        fields=[v["bins"][name]for v in rows]
        s={k:sum(z[k]for z in fields) for k in TOTAL}
        t,p,h,q=s["truth"],s["pred"],s["tp"],s["match"]
        pre=ratio(s["pred_detected"],p)
        rec=ratio(q,t)
        f=ratio(2*rec*pre,rec+pre) if rec is not None and pre is not None else None
        if pre==0 and rec==0:f=0.
        a=dict(**s,precision=pre,recall=rec,f1=f,matched_iou=ratio(s['iou_mass'],q),best_iou=ratio(s['best_mass'],t),
               split_rate=ratio(s["split"],t),merge_rate=ratio(s["in_merge"],t),missing_rate=ratio(s["missing"],s["valid"]),
               exact_precision=ratio(h,p),exact_recall=ratio(h,t),exact_f1=ratio(2*h,t+p),exact_pq=ratio(s["pq_mass"],t+p),
               exact_support=sum(1 for v in fields if v["truth"]>0),
               matched_errors={k:ratio(sum(v["sum_errors"][k] for v in fields),q) for k in ERR})
        for key in ALT:
            z=[v[key]for v in fields if v[key] is not None]
            assert len(z)==a["exact_support"]
            a[key]=mt.mean(z)
        bysize[name]=a
    table=np.sum([v["movement"]for v in rows],axis=0)
    return dict(fields=len(rows),bins=bysize,movement=table.tolist(),band_change=ratio(int(table.sum()-np.trace(table)),int(table.sum())))


def audit():
    from bench import OLD_NAMES,sim_set,limits
    stamp=signature([Path(__file__).resolve(),HERE/"metrology.py",HERE/"SIZE-STRATA.md",OUT/"size-limits.json",
                     TOOLS/"grain_nn.py",HERE/"bench.py"])
    for g in ("original","second"):
        for tag in OLD_NAMES:
            output=OUT/f"history/size/{g}/{tag}.json"
            older=OUT/f"history/synthetic/{g}/{tag}.json"
            root=OLD/g/tag
            deps={**stamp,**signature([older,root/"result.json"])}
            if output.exists():
                saved=get(output)
                assert saved["inputs"]==deps
                checked(saved["labels"])
                continue
            old=get(older)
            model=get(root/"result.json")["sha256"]
            items=[]
            paths=[]
            for fld,ref in zip(sim_set(g),old["rows"],strict=True):
                assert fld["id"]==ref["id"]==ref["die"]
                p=root/(fld["id"]+".npz")
                paths.append(p)
                with np.load(p,allow_pickle=False)as z:
                    assert str(z["model"])==model
                    extended=compute(fld,z["labels"],limits(),ref["info"])
                items.append(dict(id=fld["id"],**extended))
            summary=summarize(items)
            for k,r in summary["bins"].items():
                x=old["summary"]["instances"]["bins"][k]
                for name in ("precision","recall","f1","matched_iou","best_iou","split_rate","merge_rate"):
                    assert x[name]==r[name] or abs(x[name]-r[name])<1.e-10
            put(output,dict(inputs=deps,labels=signature(paths),rows=items,summary=summary))
            print(g,tag,summary["fields"],"move",round(summary["band_change"],5),"PQsize",
                  [round(v["exact_pq"],4) for v in summary["bins"].values()],flush=True)


if __name__=="__main__":audit()
