"""Resolution diagnostic for missed objects, independent of 4-pixel significance threshold."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parent))
from common import *
import numpy as np
from collections import Counter,defaultdict
from scipy import ndimage as ndi
import metrology as mt
import grain_nn as nn

OUTCOMES=("hit","no_id","partial_id","contained","dominant_mix","split_pixels","assignment")


def trace_tiny(r,y,limits,ref=None):
    v,t=r["valid"],r["truth"]
    o=nn.grain_overlap(y,t,v)
    assert (o.truth_ids>0).all()
    ecd=2*np.sqrt(o.truth_area*r["sx"]*r["sy"]/np.pi)
    small=mt.bands(ecd,limits)==0
    cut_ids=np.unique(t[v&~ndi.binary_erosion(v,structure=ndi.generate_binary_structure(2,1),border_value=False)])
    cut=np.isin(o.truth_ids,cut_ids)
    truth,predict=o.truth_index,o.pred_index
    valid=o.pred_ids[predict]>0
    n=len(o.truth_ids)
    pieces=np.bincount(truth[valid],minlength=n)
    nzero=np.bincount(truth[~valid],weights=o.intersection[~valid],minlength=n)
    # Strictly more than half of the measured reference area in one prediction shared with another ID.
    large=valid&(o.intersection*2>o.truth_area[truth])&(o.pred_area[predict]>o.intersection)
    substantial=np.bincount(truth[large],minlength=n)>0
    full=large&(o.intersection==o.truth_area[truth])
    held=np.bincount(truth[full],minlength=n)>0
    state=np.full(n,len(OUTCOMES)-1,np.int16)
    state[pieces>=2]=5
    state[substantial]=4
    state[held]=3
    state[nzero>0]=2
    state[nzero==o.truth_area]=1
    state[o.matched>=0]=0
    assert not np.any(small&(state==3)&(pieces!=1))
    groups={"all":small,"edge":small&cut,"interior":small&~cut,"px1":small&(o.truth_area==1),
            "px2":small&(o.truth_area==2),"px3":small&(o.truth_area==3),
            "px4plus":small&(o.truth_area>=4),"short":o.truth_area<=3}
    output={}
    for k,b in groups.items():
        c=np.bincount(state[b],minlength=len(OUTCOMES))
        output[k]=dict(n=int(c.sum()),**dict(zip(OUTCOMES,c.tolist())),spread=int(((pieces>1)&b).sum()),
                       unassigned_px=int(nzero[b].sum()),ref_px=int(o.truth_area[b].sum()))
    if ref is not None:
        base=ref['bins']['tiny']
        assert base['n']==output["all"]["n"] and base["tp"]==output["all"]["hit"]
        assert base["extreme_cuts"]==output["edge"]["n"]
    return output


def combine(items):
    rows={}
    for k in items[0]:
        total={u:sum(x[k][u]for x in items)for u in items[0][k]}
        assert sum(total[u]for u in OUTCOMES)==total["n"]
        ratio=mt.ratio
        miss=total["n"]-total["hit"]
        total.update(miss=miss,recall=ratio(total["hit"],total["n"]),absorbed_misses=ratio(total["contained"],miss),
                     spread_rate=ratio(total["spread"],total["n"]))
        rows[k]=total
    for name in ("n",*OUTCOMES,"spread","miss"):
        assert rows["all"][name]==rows["edge"][name]+rows["interior"][name]
        assert rows["all"][name]==sum(rows[f][name]for f in ["px1","px2","px3","px4plus"])
    return rows


def check():
    t=np.array([[1,1,1,2,2,2,3,3,3,4,4,4,5,5,5]])
    y=np.array([[1,1,1,0,0,0,4,4,4,4,4,5,6,7,8]])
    r=dict(valid=t>0,truth=t,sx=1,sy=1)
    q=trace_tiny(r,y,[9,10,11,12])
    assert [q["all"][key]for key in ("hit","no_id","contained","dominant_mix","split_pixels","spread")]==[2,1,0,1,1,2]
    y=np.array([[1,1,1,1,1,1,1,1,1,2,0,3,4,4,4]])
    q=trace_tiny(r,y,[9,10,11,12])
    assert [q["all"][key]for key in ("hit","no_id","contained","partial_id","spread")]==[1,0,3,1,1]
    assert combine([q,q])["edge"]["n"]==10
    print("Two small-object reference maps and classification conservation verified")


def archive():
    from bench import OLD_NAMES,sim_set,limits
    signature0=signature([Path(__file__).resolve(),HERE/"bench.py",HERE/"metrology.py",TOOLS/"grain_nn.py",OUT/"size-limits.json"])
    for group in ("original","second"):
        for tag in OLD_NAMES:
            p=OUT/f"history/tiny/{group}/{tag}.json"
            earlier=OUT/f"history/synthetic/{group}/{tag}.json"
            companion=OUT/f"history/size/{group}/{tag}.json"
            proof={**signature0,**signature([earlier,companion])}
            if p.exists():
                assert get(p)["inputs"]==proof
                continue
            checked(get(companion)["labels"])
            rows=[]
            for f,old in zip(sim_set(group),get(earlier)["rows"],strict=True):
                assert f["id"]==old["id"]
                with np.load(OLD/group/tag/(f["id"]+".npz"),allow_pickle=False)as z:
                    rows.append(dict(id=f["id"],bins=trace_tiny(f,z["labels"],limits(),old["info"])))
            a=combine([r["bins"]for r in rows])
            put(p,dict(inputs=proof,rows=rows,summary=a))
            print(group,tag,a["all"]["n"],*[a["all"][k]for k in OUTCOMES],"edge",a["edge"]["hit"],"interior",a["interior"]["hit"],flush=True)


if __name__=="__main__":
    check()
    if "--check" not in sys.argv:archive()
