"""Training-only multi-task cache. Never contains validation routes or images."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from common import *
from scipy.ndimage import distance_transform_edt
import numpy as np
from collections import Counter

BASE=OUT/"v36"
STORE=BASE/"train.npy"
N=720
TAGS=("A","B","C","D","E","G","W","T")
LINK=("D","E","G","W","T")
WARM=("W","T")
COLUMNS=("gray","valid","wall","interior","distance","inv_sqrt","weak","tiny","lo","hi","inside_valid","distance_valid")


def create(gray,ids,valid,weak,area,limit):
    if not (gray.shape==valid.shape==ids.shape==weak.shape and ids.dtype==np.uint16 and valid.dtype==bool):
        raise ValueError("Aligned train arrays required")
    if not (ids[valid]>0).all() or area<=0 or not valid.any():
        raise ValueError("Invalid train ID or area")
    wall=np.zeros_like(valid)
    for ax in (0,1):
        a,b,g=[np.moveaxis(x,ax,0) for x in (ids,valid,wall)]
        m=(a[1:]!=a[:-1])&b[1:]&b[:-1]
        g[:-1]|=m
        g[1:]|=m
    dist=distance_transform_edt(~wall) if wall.any() else np.full(gray.shape,1.e6)
    unknown=distance_transform_edt(np.pad(valid,1))[1:-1,1:-1]
    known_in=((dist<=2)|(unknown>2))&valid
    known_dist=(unknown>np.minimum(dist,12.))&valid
    n=np.bincount(ids[valid],minlength=int(ids.max())+1)
    size=n[ids]
    tiny=(4*area*size<np.pi*limit**2)&valid
    w=np.rint(255./np.sqrt(np.maximum(1,size)))
    return np.stack([gray,valid,wall,(dist>2)&valid,np.rint(255*np.minimum(1,dist/12)),w,
                     weak&valid,tiny,ids%256,ids//256,known_in,known_dist]).astype("u1")


def check():
    t=np.zeros((16,18),np.uint16)
    t[:]=257
    t[:,8:]=7
    t[8,12]=4000
    ok=np.ones(t.shape,bool)
    ok[0]=False
    ok[2,5]=False
    f=lambda t,m:create(np.zeros(t.shape,"u1"),t,m,np.zeros_like(m),256.,36.)
    z=f(t,ok)
    assert z.shape==(len(COLUMNS),*t.shape) and z[7].sum()==1 and z[7,8,12]
    assert z[2,1:,7:9].all() and not z[2,0].any() and z[2].sum()==2*15+5
    assert not z[3,4,5] and z[3,4,4] and z[4,5,7]==0
    assert not z[10,2,4] and not z[11,2,4]
    assert (z[8].astype("i")+256*z[9].astype("i")==t).all()
    for a,b in ((1,-1),(-1,1),(-1,-1)):
        assert np.array_equal(z[:,::a,::b],f(t[::a,::b],ok[::a,::b]))
    k=f(t*0+1,ok)
    assert not k[2].any() and k[4].min()==255
    print("Target invariance, void, distance, 16-bit IDs and tiny supervision OK",flush=True)


def inputs():
    files=signature([Path(__file__).resolve(),HERE/"v36/plan.md",DATA/"synth.json",OUT/"size-limits.json",
             OUT/"v35/composition/summary.json",OUT/"v35/fields/recommendation.json",OUT/"history/contacts/comparison.json"])
    table={k:v for k,v in get(DATA/"synth.json").items()if Path(k).parent==DATA/"sim-train"}
    assert len(table)==N
    checked(table)
    return files


def prepare():
    base=inputs()
    path=BASE/"train.json"
    if path.is_file():
        data=get(path)
        assert data["inputs"]==base and data["sha256"]==sha(STORE)
        print(data["counts"],flush=True)
        return
    BASE.mkdir(exist_ok=True,parents=True)
    limit=get(OUT/"size-limits.json")["limits_nm"][0]
    tmp=STORE.with_suffix(".building")
    cache=np.lib.format.open_memmap(tmp,mode="w+",dtype="u1",shape=(N,len(COLUMNS),256,384))
    counts=Counter()
    scales=set()
    for i in range(N):
        p=DATA/"sim-train"/f"synthetic-{640000+i}.npz"
        with np.load(p,allow_pickle=False)as z:
            area=float(z["area"])
            a=create(z["gray"],z["labels"],z["valid"],z["weak"],area,limit)
            scales.add(area)
            assert np.array_equal(a[8]+a[9].astype("i")*256,z["labels"])
            for j in (1,2,3,6,7,10,11):counts[COLUMNS[j]]+=int(a[j].sum())
            cache[i]=a
        if (i+1)%120==0:print(i+1,flush=True)
    cache.flush()
    del cache
    os.replace(tmp,STORE)
    put(path,dict(inputs=base,columns=COLUMNS,sha256=sha(STORE),rows=N,first=640000,
                  last=640719,area_nm2=sorted(scales),counts=dict(counts),limit_nm=limit))
    print(counts,len(scales),"pixel area settings",flush=True)

if __name__=="__main__":
    check()
    if "--check"not in sys.argv:prepare()
