"""Report how the selected *development* epoch changes with the scoring weights.

The networks and test candidates are never updated by this calculation. Each row includes
both recorded routes, so the counterfactual score may also change which route is preferred.
"""
from pathlib import Path
import sys
import math
import json
from collections import Counter

COMPONENTS=("f1_2px","f1_1px","weak","merging","splitting","size_recall","instance_f1","measurement")
WEIGHTS=(20.,10.,15.,12.,8.,15.,10.,10.)


def components(r):
    size=r["size_recall"]
    weights=[(size[k],w) for k,w in (("small",2.),("middle",1.),("large",1.)) if size[k]["reviewed"]]
    values=[(v["matched"]/v["reviewed"],w) for v,w in weights]
    if r["ecd_missing"] or not values or not size["reviewed"]:
        return None
    return (1-r["final_f1"],1-r["final_f1_1px"],
            None if r["final_weak_recall"] is None else 1-r["final_weak_recall"],
            size["merge_excess"]/size["reviewed"],size["split_excess"]/size["reviewed"],
            1-sum(v*w for v,w in values)/sum(w for v,w in values),
            1-r["instance_f1_50"],(r["count_error"]+r["size_error"])/2)


def sensitivity(j):
    entries=[]
    for row in j["validation_history"]:
        other=row.get("without_refinement",row.get("with_refinement"))
        for i,r in enumerate((row,other)):
            if not r:
                continue
            v=components(r)
            if v is None:
                continue
            if i:
                route="none" if "without_refinement" in row else "r3-multiscale-links/v1"
            else:
                route=row["pair_refinement"]
            entries.append((row["epoch"],route,r,v))
    def score(item, weights):
        epoch,route,r,v=item
        loss=sum(w*t for w,t in zip(weights,v,strict=True) if t is not None)
        loss/=sum(w for w,t in zip(weights,v,strict=True) if t is not None)
        small=r["size_recall"]["small"]["recall"]
        return (loss, -small if small is not None else 1, v[-1],v[-2],v[0],epoch,route!="none")
    def best(weights):
        item=min(entries,key=lambda e:score(e,weights))
        epoch,route,r,vs=item
        return dict(epoch=epoch,route=route,score=score(item,weights)[0],
                    f1=r["final_f1"],weak=r["final_weak_recall"],
                    small=r["size_recall"]["small"],instance=r["instance_f1_50"],merge=vs[3],
                    split=vs[4],measurement=vs[-1])
    for e in entries:
        if not math.isclose(score(e,WEIGHTS)[0],e[2]["selection_loss"],rel_tol=1e-12):
            raise ValueError("Stored score mismatch")
    selected=best(WEIGHTS)
    if (selected["epoch"],selected["route"])!=(j["best_epoch"],j["pair_refinement"]):
        raise ValueError("Selection replay mismatch")
    changes={}
    for i,k in enumerate(COMPONENTS):
        for m in (.75,1.25):
            w=list(WEIGHTS)
            w[i]*=m
            changes[f"{k}_{m}"]=best(w)
    no_size=list(WEIGHTS)
    no_size[5]=0.
    old=j["validation"]["epoch_comparison"]["error_only_best_epoch"]
    old_row=j["validation_history"][old-1]
    counter=Counter(str(r["epoch"]) for r in changes.values())
    return dict(selected=selected,weights=dict(zip(COMPONENTS,WEIGHTS)),one_at_a_time=changes,
                same_selection=sum((r["epoch"],r["route"])==(selected["epoch"],selected["route"])
                                   for r in changes.values()),epoch_counts=dict(counter),
                equal=best([1.]*len(WEIGHTS)),no_size=best(no_size),error_only=dict(epoch=old,
                  small=old_row["size_recall"]["small"],f1=old_row["final_f1"],weak=old_row["final_weak_recall"],
                  measurement=old_row["mean_count_size_error"]),
                s5=j["validation"]["epoch_comparison"]["s5_best_epoch"])


if __name__=="__main__":
    for path in map(Path,sys.argv[1:]):
        result=sensitivity(json.loads(path.read_bytes()))
        print(path.name,result["selected"]["epoch"],result["same_selection"],result["epoch_counts"],
              *(result[k]["epoch"] for k in ("equal","no_size","error_only")))
