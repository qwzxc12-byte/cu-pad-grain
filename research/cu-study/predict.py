"""Sliding field inference, portable weight loading and fixed boundary diagnostics."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parent))
from common import *
from learn import settings, process_memory, reload
from models import normalize,build,ARCHS
from score import stats,grow,aggregate,rule
from grain_nn import label_boundaries,read_gray
from skimage.morphology import skeletonize
from time import perf_counter
import numpy as np
import torch
import cv2
import gc
import math


def load_model(folder,device="cpu",builder=build):
    folder=Path(folder)
    row=get(folder/"run.json")
    f=folder/"model.pt"
    if sha(f)!=row["sha256"]:raise ValueError("Weight checksum differs")
    z=reload(f)
    for k in ("arch","seed"):
        if z[k]!=row["cfg"][k]:raise ValueError("Wrong model "+k)
    if z["cut"]!=row["dev"]["cut"] or z["epoch"]!=row["epoch"]:
        raise ValueError("Wrong calibration or training stage")
    m=builder(z["arch"])
    m.load_state_dict(z["model"],strict=True)
    if sum(p.numel() for p in m.parameters())!=row["params"]:
        raise ValueError("Unexpected parameter count")
    m=m.eval().to(device,memory_format=torch.channels_last)
    return m,z["cut"]


def sync(device):
    if str(device).startswith("cuda"):torch.cuda.synchronize()


def window(n,step=128):
    if n<1 or step<1 or step>192:raise ValueError("Invalid size or overlap")
    size=max(n+64,192)
    offsets=np.rint(np.linspace(0,size-192,math.ceil((size-192)/step)+1)).astype(int)
    return list(map(int,offsets)),(32,size-32-n)


@torch.inference_mode()
def batches(m,x):
    t=torch.as_tensor(x,device=next(m.parameters()).device,dtype=torch.float32)[:,None]/255.
    p=m(normalize(t))
    result=p.float().cpu().numpy()
    if len(result)!=len(x) or not np.isfinite(result).all() or result.min()<0. or result.max()>1.:
        raise ValueError("Non-finite or out-of-range scores")
    return result


def adaptive(m,x,events,op=batches,allow_cpu=False):
    try:
        return op(m,x)
    except torch.cuda.OutOfMemoryError:
        events.append(dict(event="oom",batch=len(x),at=now()))
    gc.collect()
    if torch.cuda.is_available():torch.cuda.empty_cache()
    if len(x)>1:
        i=len(x)//2
        return np.concatenate([adaptive(m,v,events,op,allow_cpu) for v in (x[:i],x[i:])])
    if allow_cpu and next(m.parameters()).is_cuda:
        events.append(dict(event="cpu_requested",at=now()))
        return op(m.cpu(),x)
    raise torch.cuda.OutOfMemoryError("Cannot run a single tile. Select CPU to retry.")


def tiled(m,image,batch=4,step=128,events=None,op=batches,allow_cpu=False):
    if image.dtype!=np.uint8 or image.ndim!=2 or image.size==0 or batch<1:
        raise ValueError("One nonempty gray uint8 field and a positive batch size required")
    if events is None:events=[]
    h,w=image.shape
    ys,pady=window(h,step)
    xs,padx=window(w,step)
    g=np.pad(image,(pady,padx),mode="reflect")
    items=[np.s_[y:y+192,x:x+192] for y in ys for x in xs]
    norm=np.zeros(g.shape,np.float32)
    total=None
    axis=np.sin(np.pi*(np.arange(192)+.5)/192)**2
    win=np.maximum(.01,axis[:,None]*axis[None,:]).astype("f")
    for i in range(0,len(items),batch):
        cuts=items[i:i+batch]
        result=adaptive(m,np.stack([g[sl] for sl in cuts]),events,op,allow_cpu)
        if result.ndim!=4 or result.shape[-2:]!=(192,192):raise ValueError("Unexpected tile prediction")
        if total is None:total=np.zeros((result.shape[1],*g.shape),np.float32)
        for sl,t in zip(cuts,result,strict=True):
            norm[sl]+=win
            total[(slice(None),)+sl]+=win*t
    assert float(norm.min())>0
    np.divide(total,norm[None],out=total)
    return np.clip(total[:,32:32+h,32:32+w],0.,1.).copy()


def transform(arr,i):
    x=np.rot90(arr,i%4,axes=(-2,-1))
    return x[...,::-1] if i>=4 else x


def invert(arr,i):
    return np.rot90(arr[...,::-1] if i>=4 else arr,-i%4,axes=(-2,-1))


def views(m,raw,n=1,events=None,first=None,**kw):
    if n not in (1,2,4,8):raise ValueError(n)
    sx=sxx=None
    for i in range(n):
        a=first if i==0 and first is not None else invert(tiled(m,transform(raw,i),events=events,**kw),i)
        if sx is None:
            sx=a.astype("f",copy=True)
            sxx=np.square(a)
        else:
            sx+=a
            sxx+=a*a
    mean=sx/n
    return mean,np.sqrt(np.maximum(sxx/n-mean*mean,0)) if n>1 else None


def calibrated(p,roi,cut):
    if p.shape!=roi.shape or p.ndim!=2:raise ValueError("Expected probability per pixel")
    return grow(p,roi,cut)


def raw_map(p,roi):
    return skeletonize(np.ascontiguousarray((p>=.5)&roi))


def dev_fields():
    rule.ROOT=(DATA/"labels").resolve()
    fields=rule.field_sets("tune")
    assert len(fields)==4 and {x["key"] for x in fields}=={r["key"] for r in get(DATA/"index.json")["tune"]}
    for f in fields:
        f["raw"]=read_gray(rule.ROOT/"fields"/f["key"]/"input/image.pgm")
    return fields


def evaluate_map(f,edge,full=True):
    return dict(key=f["key"],doi=f["doi"],tiles=len(f["tiles"]),
                **stats(edge,f["truth"],f["valid"],f["weak"],f["core"],full))


def write_npz(dest,**items):
    dest=Path(dest)
    dest.parent.mkdir(parents=True,exist_ok=True)
    temp=dest.with_suffix(".partial")
    with temp.open("wb") as file:np.savez_compressed(file,**items)
    os.replace(temp,dest)


def map_identity(pix,key,**opts):
    return digest((digest(pix.tobytes())+key+json.dumps(opts,sort_keys=True)).encode("utf8"))


def read_npz(path,key):
    with np.load(path,allow_pickle=False) as z:
        if str(z["key"])!=key:raise ValueError("Stale inference "+str(path))
        return {k:z[k] for k in z.files if k!="key"}
