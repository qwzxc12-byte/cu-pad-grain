"""Historical 0.4.33 component audit using only cached training-study development scores."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parent))
from common import *
os.environ["CUDA_VISIBLE_DEVICES"]=""
from bench import sim_set,score_sim,aggregate_sim,limits
from grain_links import _cores,_contacts
from cu_affinity import complete,group_regions,load_cost
from tiny import trace_tiny,combine
import numpy as np
from collections import Counter,defaultdict
from statistics import fmean

TAGS=("linksB","linksB2","linksB3")
ROOT_A=OUT/"history/contacts"
PRESET=dict(core=.05,singleton=.36,cutoff=.4,prior=.5,balance=.4)


def masks(scores,roi,params):
    prior=roi.astype("u4")
    assert scores.shape==(8,*prior.shape) and np.isfinite(scores).all() and 0<=scores.min()<=scores.max()<=1
    seeds=_cores(prior,scores,core=.05,singleton=.36)
    pairs=_contacts(seeds,prior,scores)
    yield "seeds",complete(seeds,roi)
    yield "rules",complete(group_regions(seeds,pairs),roi)
    yield "average",complete(group_regions(seeds,pairs,params,cutoff=.4,balance=.4,prior=1.),roi)
    yield "B2",complete(group_regions(seeds,pairs,params,cutoff=.4,balance=.4,prior=.5),roi)


def trace(tag):
    net=S33/tag
    scores=S33/"synth"/tag
    values=S33/"synth-fit"/tag
    parsed=get(net/"selection.json")
    epoch=parsed["winner"]
    model=net/f"links-{epoch}.pt"
    assert sha(model)==read(scores/"head.sha").strip()
    checkpoint=get(values/"variant-B2.json")
    assert checkpoint["params"]==PRESET and checkpoint["name"]==tag
    params=load_cost(get(values/"parameters.json"))
    files=signature([net/"selection.json",model,values/"variant-B2.json",values/"parameters.json",
                     *[scores/f"synthetic-{j}.npy" for j in range(740000,740018)],
                     TOOLS/"grain_links.py",TOOLS/"cu_affinity.py",HERE/"bench.py",HERE/"tiny.py",HERE/"metrology.py",Path(__file__).resolve()])
    path=ROOT_A/(tag+".json")
    if path.exists():
        assert get(path)["inputs"]==files
        return get(path)
    data=defaultdict(list)
    for r,previous in zip(sim_set("tune"),checkpoint["fields"],strict=True):
        assert r["id"]==previous["id"] and r["id"]==previous["die"] and r["die"]==r["id"]
        p=np.load(scores/(r["id"]+".npy"),allow_pickle=False)
        for label,y in masks(p,r["roi"],params):
            out=score_sim(r,y)
            out["tiny"]=trace_tiny(r,y,limits(),out["info"])
            if label=="B2":
                for k,x in previous["metrics"].items():
                    if isinstance(x,float):assert abs(out["metrics"][k]-x)<1e-10,(tag,r["id"],k,x,out["metrics"][k])
                    else:assert out["metrics"][k]==x,(tag,r["id"],k)
            data[label].append(out)
    summaries={}
    for key,group in data.items():
        scores=aggregate_sim(group)
        tiny=combine([x["tiny"]for x in group])
        summaries[key]=dict(scores=scores["scores"],tiny=tiny,contacts=scores["contacts"])
        print(tag,epoch,key,*[round(scores["scores"][m],5)for m in ("final_f1","instance_f1_50","count_error","merge_excess","split_excess")],
            tiny["interior"]["hit"],tiny["edge"]["hit"],flush=True)
    if tag=="linksB":
        base=get(BOOK/"freeze.json")["dev"]["synth"]
        for k in ("count_error","size_error","instance_f1_50"):
            assert abs(summaries["B2"]["scores"][k]-base[k])<1e-10
    doc=dict(inputs=files,seed=parsed["seed"],epoch=epoch,summaries=summaries,rows=data)
    put(path,doc)
    return doc


def main():
    checked({x:h for x,h in get(BOOK/"freeze.json")["inputs"].items()if x in ("tools/grain_links.py","tools/cu_affinity.py")})
    data={tag:trace(tag)["summaries"]for tag in TAGS}
    put(ROOT_A/"comparison.json",dict(notes="0.4.33 development only",rows=data,settings=PRESET))


if __name__=="__main__":main()
