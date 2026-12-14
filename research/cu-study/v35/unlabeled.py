"""Image-only proposals. Evaluation masks do not enter any segmentation routine."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from common import *
from score import aggregate,stats
from domain import edges
from scipy import ndimage as ndi
from scipy.linalg import eigh
from skimage.segmentation import slic,felzenszwalb,watershed
from skimage.measure import label
from skimage.morphology import h_minima
import numpy as np
import cv2
from time import perf_counter
from functools import lru_cache

MODELS=("intensity","mixture","texture","slic","spectral","watershed","graph","masked")
D=OUT/"v35"/"unlabeled"


def prep(raw):
    if raw.ndim!=2 or raw.dtype!=np.uint8 or not raw.size:raise ValueError("Invalid gray tile")
    x=cv2.GaussianBlur(raw.astype("f"),(7,7),1.1)
    a,b=np.percentile(x,[1,99])
    y=np.clip((x-float(a))/max(float(b-a),1.),0,1)
    dx=cv2.Sobel(y,cv2.CV_32F,1,0,scale=.125)
    dy=cv2.Sobel(y,cv2.CV_32F,0,1,scale=.125)
    g=np.hypot(dx,dy)
    return y,g


def components(d,threshold=12):
    z=label(d.astype("i4")+1,background=0,connectivity=1)
    keep=np.bincount(z.reshape(-1))>=threshold
    keep[0]=False
    target=keep[z]
    if not target.any():return np.ones(z.shape,"i4")
    if not target.all():
        loc=ndi.distance_transform_edt(~target,return_distances=False,return_indices=True)
        z=z[tuple(loc)]
    return (np.unique(z,return_inverse=True)[1].reshape(z.shape)+1).astype("u4")


def means(f,k=5):
    f=np.ascontiguousarray(f,dtype=np.float32)
    cv2.setRNGSeed(35173)
    if len(f)<k or f.std(0).max()<1.e-7:return np.zeros(len(f),np.int32)
    _,idx,_=cv2.kmeans(f,k,None,(cv2.TERM_CRITERIA_EPS|cv2.TERM_CRITERIA_MAX_ITER,24,1.e-4),1,cv2.KMEANS_PP_CENTERS)
    return idx[:,0]


def mixture(x):
    # Deterministic source histogram EM, 256 bins. No learned prior shared across fields.
    gray=np.clip(np.rint(x*255),0,255).astype("u1")
    h=np.bincount(gray.ravel(),minlength=256)
    bins=np.arange(256)[:,None]/255
    mu=np.quantile(x,[.1,.3,.5,.7,.9])[None,:]
    var=np.full((1,5),.035)
    pi=np.full((1,5),.2)
    for _ in range(30):
        p=np.exp(-.5*(bins-mu)**2/var)*pi/np.sqrt(var)
        r=p/np.maximum(p.sum(1,keepdims=True),1e-20)*h[:,None]
        n=np.maximum(1.e-12,r.sum(0,keepdims=True))
        mu=(r*bins).sum(0,keepdims=True)/n
        var=np.maximum((r*(bins-mu)**2).sum(0,keepdims=True)/n,.0005)
        pi=n/h.sum()
    p=np.exp(-.5*(bins-mu)**2/var)*pi/np.sqrt(var)
    return p.argmax(1)[gray]


def patch_graph(x):
    cells=slic(x,n_segments=169,compactness=.21,sigma=0,start_label=0,channel_axis=None)
    ids=cells.ravel()
    mu=np.bincount(ids,weights=x.ravel())/np.maximum(1,np.bincount(ids))
    if len(mu)<6:return cells
    a=np.zeros((len(mu),len(mu)),np.float64)
    for arr in [cells,cells.T]:
        mask=arr[:-1]!=arr[1:]
        i=arr[:-1][mask]
        j=arr[1:][mask]
        a[i,j]=a[j,i]=np.exp(-((mu[i]-mu[j])/.15)**2)+.0001
    d=np.sqrt(np.maximum(a.sum(0),1.e-8))
    lap=np.eye(len(mu))-a/d[None,:]/d[:,None]
    _,b=eigh(lap,subset_by_index=(0,4))
    return means(b/np.maximum(np.linalg.norm(b,axis=1,keepdims=True),1.e-8))[cells]


@lru_cache(1)
def masked():
    import torch
    from models import build
    d=OUT/"v35/jobs"/f"hybrid-mask-p100-d1-s{SEEDS[0]}"
    r=get(d/"run.json")
    assert r["epoch"]==32 and r["cfg"]["mode"]=="mask" and r["cfg"]["labels"]==0
    assert sha(d/"model.pt")==r["sha256"]
    st=torch.load(d/"model.pt",map_location="cpu",weights_only=True)
    m=build("hybrid").eval()
    m.load_state_dict(st["model"],strict=True)
    return m,r["sha256"]


def deep(raw):
    import torch
    from torch.nn import functional as F
    from models import normalize
    with torch.inference_mode():
        m,_=masked()
        z=normalize(torch.as_tensor(raw.astype("f"))[None,None]/255.)
        for i in range(3):
            z=m.enc[i](F.max_pool2d(z,2) if i else z)
        z=F.normalize(z,dim=1)
        features=z[0].flatten(1).T.numpy()
        patches=means(features).reshape(z.shape[-2:])
        return cv2.resize(patches.astype("f"),raw.shape[::-1],interpolation=cv2.INTER_NEAREST).astype("i4")


def propose(raw,method):
    x,g=prep(raw)
    if x.std()<1e-6:return np.ones(raw.shape,"u4")
    if method=="intensity":q=means(x.reshape(-1,1)).reshape(x.shape)
    elif method=="mixture":q=mixture(x)
    elif method=="texture":
        sd=np.maximum(cv2.blur(x*x,(11,11))-cv2.blur(x,(11,11))**2,0)**.5
        f=np.stack([x,sd*1.4,cv2.blur(g,(7,7))*3],axis=-1)
        q=means(f.reshape(-1,3)).reshape(x.shape)
    elif method=="slic":
        q=slic(x,n_segments=81,compactness=.18,start_label=0,channel_axis=None)
    elif method=="spectral":q=patch_graph(x)
    elif method=="watershed":
        norm=g/max(float(np.percentile(g,98)),.005)
        marks=ndi.label(h_minima(norm,.12))[0]
        if not marks.any():marks.flat[norm.argmin()]=1
        q=watershed(norm,markers=marks)
    elif method=="graph":q=felzenszwalb(x,scale=70,sigma=.7,min_size=32,channel_axis=None)
    elif method=="masked":q=deep(raw)
    else:raise KeyError(method)
    return components(q)


def changed(x,mode,seed):
    rng=np.random.default_rng([seed,3534])
    if mode=="noise":
        y=x+rng.normal(0,8,x.shape)
    elif mode=="slope":y=x+np.linspace(-35,35,x.shape[1])[None,:]
    else:raise KeyError(mode)
    return np.clip(np.rint(y),0,255).astype("u1")


def benchmark(method):
    cv2.setNumThreads(1)
    cv2.ocl.setUseOpenCL(False)
    spec=signature([HERE/p for p in ("v35/unlabeled-plan.md","v35/unlabeled.py","score.py","domain.py","models.py")]+
                   [DATA/"manifest.json",OUT/"hold/lock.json"])
    if method=="masked":
        import torch
        torch.set_num_threads(2)
        spec["mask_checkpoint"]=masked()[1]
    d=D/method
    d.mkdir(parents=True,exist_ok=True)
    report=d/"dev.json"
    if report.exists():
        r=get(report)
        if r["inputs"]!=spec:raise ValueError(method)
        checked(r["outputs"])
        return r
    details={}
    paths=[]
    started=now()
    a=np.load(DATA/"tune.npy")
    info=get(DATA/"index.json")["tune"]
    for condition in ["normal","noise","slope"]:
        rows=[]
        fields=[]
        timings=[]
        for i,((raw,edge,valid,weak),r) in enumerate(zip(a,info,strict=True)):
            x=raw if condition=="normal" else changed(raw,condition,i)
            t=perf_counter()
            ids=propose(x,method)
            timings.append(perf_counter()-t)
            pred=edges(ids)
            check=stats(pred,edge>0,valid>0,weak>0,full=True)
            rows.append(dict(key=r["tile"],doi=r["doi"],edit_px=int(((pred!=(edge>0))&(valid>0)).sum()),
                             pieces=len(np.unique(ids)),**check))
            fields.append(ids)
        details[condition]=dict(**aggregate(rows),seconds=timings,regions=float(np.median([r["pieces"] for r in rows])),
            edit_ratio=sum(r["edit_px"] for r in rows)/sum(r["reference"] for r in rows))
        path=d/(condition+".npy")
        np.save(path,np.stack(fields).astype("u2"),allow_pickle=False)
        paths.append(path)
    support=get(OUT/"hold/lock.json")["unlabeled"]
    data=np.load(DATA/"unlabeled.npy",mmap_mode="r")
    ids=[]
    proposals=[]
    for i in support:
        x=data[i]
        pred=propose(x,method)
        assert pred.min()>0 and pred.max()<65535
        other=propose(changed(x,"slope",i),method)
        u,n=np.unique(pred,return_counts=True)
        e=edges(pred)
        # This is self-agreement between two renderings, never accuracy on these images.
        s=stats(edges(other),e,np.ones(e.shape,bool),np.zeros_like(e))
        proposals.append(dict(i=i,pieces=len(u),under32=int((n<32).sum()),stability=s["f1"],n_edges=int(e.sum())))
        ids.append(pred)
    path=d/"support.npy"
    np.save(path,np.stack(ids).astype("u2"),allow_pickle=False)
    paths.append(path)
    out=dict(method=method,inputs=spec,started=started,ended=now(),dev=details,outputs=signature(paths),support=proposals)
    put(report,out)
    return out


def main():
    args=sys.argv[1:] or list(MODELS[:-1])
    for m in args:
        r=benchmark(m)
        print(m,now(),[round(r["dev"][k]["macro"]["f1"],4) for k in ("normal","noise","slope")],flush=True)
    if all((D/m/"dev.json").exists() for m in MODELS):
        rows={m:get(D/m/"dev.json")["dev"]["normal"]["macro"] for m in MODELS}
        ranking=sorted(rows,key=lambda m:(-rows[m]["quality"],-rows[m]["precision"],m))
        put(D/"summary.json",dict(ranking=ranking,rows=rows,at=now()))
        print("ranking",ranking,flush=True)


if __name__=="__main__":main()
