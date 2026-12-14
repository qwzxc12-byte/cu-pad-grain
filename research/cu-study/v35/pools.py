"""Only train-role pixels may enter any learning stream, including masked pretraining."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from common import *
from learn import pack,augment
from domain import edges
from scipy import ndimage as ndi
import numpy as np
import cv2
import functools
from collections import defaultdict

D=OUT/"v35"
H=OUT/"hold"
INDEX=get(DATA/"index.json")
CHOICE=get(H/"lock.json")
AUDIT=get(H/"review.json")
DRAW=int(CHOICE["budget"])
STORE=D/"synthetic.npy"


def verify():
    checked(CHOICE["files"])
    checked(get(DATA/"manifest.json")["inputs"])
    assert len(CHOICE["unlabeled"])==178 and 182 not in CHOICE["unlabeled"]
    forbidden={row["doi"] for role in ["tune","heldout_metadata"] for row in INDEX[role]}
    forbidden|={row["doi"] for row in get(H/"screen.json")["new"].values()}
    for role in ("train","unlabeled"):
        assert not any(x["doi"] in forbidden for x in INDEX[role])


def real_ids(budget,draw=DRAW):
    return AUDIT["budgets"][str(draw)][str(budget)]["indices"]


def gray_all():
    # No validity map or target can be returned by this function.
    return np.load(DATA/"train.npy",mmap_mode="r",allow_pickle=False)[:,0]


@functools.lru_cache(maxsize=2)
def labeled(budget,draw=DRAW):
    pick=real_ids(budget,draw)
    y=np.load(DATA/"train.npy",mmap_mode="r",allow_pickle=False)
    return pack(y[pick])


def unlabeled(budget=100,draw=DRAW,include_all=False):
    support=CHOICE["unlabeled"]
    base=np.load(DATA/"unlabeled.npy",mmap_mode="r",allow_pickle=False)[support]
    allowed=set() if include_all else set(real_ids(budget,draw))
    more=[i for i in range(len(INDEX["train"])) if i not in allowed]
    labels=[f"u{x:03d}" for x in support]+[f"hidden{x:03d}" for x in more]
    if more:base=np.concatenate([base,gray_all()[more]])
    if not include_all:
        assert not set(more)&allowed
    assert len(base)==len(labels) and base.ndim==3 and base.dtype==np.uint8
    return base,labels


def prepare_sim():
    D.mkdir(exist_ok=True,parents=True)
    path=D/"synthetic.json"
    spec=signature([HERE/"v35/pools.py",HERE/"domain.py",DATA/"synth.json"])
    if path.is_file():
        s=get(path)
        if s["inputs"]!=spec or sha(STORE)!=s["sha256"]:raise ValueError("Stale synthetic cache")
        return
    records=sorted((DATA/"sim-train").glob("*.npz"))
    assert len(records)==720
    checked({k:v for k,v in get(DATA/"synth.json").items() if Path(k).parent==DATA/"sim-train"})
    tmp=STORE.with_suffix(".partial")
    mem=np.lib.format.open_memmap(tmp,mode="w+",dtype="u1",shape=(720,5,256,384))
    for i,p in enumerate(records):
        assert p.stem==f"synthetic-{640000+i:06d}"
        with np.load(p,allow_pickle=False) as z:
            valid=z["valid"]
            edge=edges(z["labels"])&valid
            dist=ndi.distance_transform_edt(~edge)**2 if edge.any() else np.full(valid.shape,255)
            mem[i]=np.stack([z["gray"],edge,valid,z["weak"]&edge,np.rint(dist).clip(0,255)])
    mem.flush()
    del mem
    os.replace(tmp,STORE)
    put(path,dict(inputs=spec,sha256=sha(STORE),n=len(records)))


@functools.lru_cache(1)
def sim():
    return np.load(STORE,mmap_mode="r",allow_pickle=False)


def synth_samples(count,seed,epoch):
    rng=np.random.default_rng([seed,epoch,7242])
    img=sim()
    batch=[]
    ids=rng.choice(len(img),count,replace=False)
    for i in ids:
        for _ in range(6):
            y=rng.integers(65)
            x=rng.integers(193)
            crop=img[i,:,y:y+192,x:x+192]
            if crop[2].mean()>=.25:break
        batch.append(crop)
    a=np.stack(batch).astype("f")
    a[:,0]/=255.
    a[:,4]=np.exp(-.5*a[:,4]/(1.18**2))
    return a


def draw_ids(n,count,rng):
    if n<=0:raise ValueError("empty source")
    return np.concatenate([rng.permutation(n) for _ in range((count+n-1)//n)])[:count]


def images(arr,seed,ep,amount=136):
    ids=draw_ids(len(arr),amount,np.random.default_rng([seed,ep,57]))
    return arr[ids]


def randomize(a,seed,ep):
    """Noise, contrast and illumination only. No interpolation of annotations or extra deformations."""
    rng=np.random.default_rng([seed,ep,555])
    for x in a[:,0]:
        if rng.random()<.7:
            x[:]=cv2.GaussianBlur(x,(9,9),rng.uniform(.45,1.9))
        x[:]=(x-x.mean())*rng.uniform(.42,1.6)+x.mean()+rng.uniform(-.18,.18)
        x[:]+=rng.normal(0,rng.uniform(.002,.035),x.shape).astype('f')
        x[:]+=cv2.resize(rng.normal(0,.06,(3,3)).astype('f'),x.shape[::-1],interpolation=cv2.INTER_CUBIC)
        np.clip(x,0,1,out=x)
    return a


def epoch_data(mode,seed,ep,budget=100,draw=DRAW):
    if mode=="sim":
        a=synth_samples(136,seed,ep)
    else:
        a=images(labeled(budget,draw),seed,ep)
    if mode in ("mixed","lowmix","randomize","align","stylemix"):
        n=1 if mode=="lowmix" else 2
        s=synth_samples(34*n,seed,ep)
        if mode=="randomize":randomize(s,seed,ep)
        if mode=="stylemix":
            # Global mean and scale transfer retains pixel coordinates.
            src=s[:,0]
            dst=a[:34*n,0]
            mu=lambda x:x.mean((1,2),keepdims=True)
            sd=lambda x:x.std((1,2),keepdims=True)
            src[:]=np.clip((src-mu(src))*np.clip(sd(dst)/(sd(src)+1e-4),.3,3.)+mu(dst),0.,1.)
        a.reshape(34,4,5,192,192)[:,-n:]=s.reshape(34,n,5,192,192)
    return augment(a,seed,ep,style=(mode=="style"))


def pairs(base,seed,ep,n=68):
    rng=np.random.default_rng([seed,ep,387])
    ids=draw_ids(len(base),n,rng)
    x=base[ids,None].astype("f")/255.
    # The weak and strong view have the exact same coordinates.
    for g in x:
        v=np.rot90(g,int(rng.integers(4)),axes=(1,2))
        if rng.random()<.5:v=v[...,::-1]
        g[:]=v.copy()
    strong=x.copy()
    randomize(strong,seed,ep)
    return x,strong,ids


def masked_data(base,seed,ep):
    rng=np.random.default_rng([seed,ep,577])
    b=images(base,seed,ep)
    v=augment(b[:,None].astype("f")/255.,seed,ep)
    mask=rng.random((len(b),1,24,24))<.55
    mask=np.repeat(np.repeat(mask,8,axis=2),8,axis=3)
    return np.concatenate([v,mask.astype("f")],axis=1)


if __name__=="__main__":
    verify()
    for budget in [10,25,50,75,100]:
        n=len(real_ids(budget))
        g,ids=unlabeled(budget)
        assert n+len(g)==314
        print(budget,n,len(g),flush=True)
    prepare_sim()
    print("ready",sim().shape,flush=True)
