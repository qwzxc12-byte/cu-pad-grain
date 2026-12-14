"""Training-domain diagnostics, no models, no comparison or selection on the final photos."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parent))
from common import *
from collections import defaultdict
import cv2
import numpy as np
from scipy import ndimage as ndi

def edges(labels):
    e=np.zeros(labels.shape,bool)
    for axis in (0,1):
        a,b=np.moveaxis(labels,axis,0)[:-1],np.moveaxis(labels,axis,0)[1:]
        np.moveaxis(e,axis,0)[:-1]|=(a!=b)&(a>0)&(b>0)
    return e

def metrics(raw,truth,v,w):
    x=raw.astype("f")
    stats={}
    def assign(k,arr):
        stats[k]=float(np.median(arr)) if np.size(arr) else None
    def ratio(k,num,den):
        stats[k]=float(num/den) if den else None
    valid=v.astype(bool)
    edge=truth.astype(bool)&valid
    weak=w.astype(bool)&edge
    t8=valid.astype("u1")
    core=valid&(cv2.boxFilter(t8.astype("f"),-1,(11,11),normalize=True,borderType=cv2.BORDER_CONSTANT)>.9999)
    vals=x[valid]
    stats.update(mean=float(vals.mean()),sd=float(vals.std()),dynamic=float(np.ptp(np.percentile(vals,[5,95]))))
    ratio("line_density",edge.sum(),valid.sum())
    ratio("weak_fraction",weak.sum(),edge.sum())
    # 'Interior' is a proxy away from a reviewed line, not a real grain number.
    dist=ndi.distance_transform_edt(~edge) if edge.any() else np.full(x.shape,np.inf)
    interior=(dist>5)&core
    low=cv2.GaussianBlur(x,(5,5),.85)
    g1=cv2.Sobel(low,cv2.CV_32F,1,0,scale=1/8)
    g2=cv2.Sobel(low,cv2.CV_32F,0,1,scale=1/8)
    mag=np.hypot(g1,g2)
    mu=cv2.blur(x,(11,11))
    std=np.maximum(0,cv2.blur(x*x,(11,11))-mu*mu)**.5
    assign("local_sd",std[core])
    assign("inside_sd",std[interior])
    assign("inside_residual",np.abs(x-low)[interior])
    assign("inside_gradient",mag[interior])
    assign("edge_gradient",mag[core&edge])
    assign("weak_gradient",mag[core&weak])
    assign("strong_gradient",mag[core&edge&~weak])
    lap=cv2.Laplacian(x,cv2.CV_32F)
    assign("abs_laplace",np.abs(lap)[core])
    if core.any():
        ratio("axis_bias",abs(np.mean(g1[core]**2)-np.mean(g2[core]**2)),np.mean(mag[core]**2))
    if edge.any():
        assign("intercept_px",dist[core])
        assign("edge_contrast",std[core&edge])
    # Full width at half maximum of gradient along local intensity normal within +/- 5 px.
    rows,cols=np.nonzero(core&edge&(mag>.5))
    if len(rows):
        gy=g2[rows,cols]/mag[rows,cols]
        gx=g1[rows,cols]/mag[rows,cols]
        steps=np.arange(-5,6,dtype='f')[:,None]
        sample=cv2.remap(mag,(cols+gx*steps).astype("f"),(rows+gy*steps).astype("f"),cv2.INTER_LINEAR)
        ids=sample[4:7].argmax(0)+4
        peak=sample[ids,np.arange(len(rows))]
        hit=sample>=.5*peak
        coords=np.arange(11)[:,None]
        left=np.max(np.where((coords<ids)&~hit,coords,-1),axis=0)
        right=np.min(np.where((coords>ids)&~hit,coords,11),axis=0)
        ok=(left>=0)&(right<11)
        assign("gradient_width_px",(right-left-1)[ok])
        ratio("width_measurable",ok.sum(),len(rows))
    # Three neighbors after one-pixel thinning approximate junctions. Thick and clipped labels bias this proxy.
    from skimage.morphology import skeletonize
    sk=skeletonize(edge)
    count=ndi.convolve(sk.astype("u1"),np.ones((3,3),"u1"),mode="constant")
    hits=ndi.label((count>=4)&sk&core,np.ones((3,3)))[1]
    ratio("junctions_per_kpx",hits*1000,core.sum())
    # Boundaries of 8-pixel blocks are not aligned for unknown crops. Record peak periodic modulation only.
    mod=[]
    for axis in [0,1]:
        m=np.moveaxis(core,axis,0)
        dy=np.abs(np.diff(np.moveaxis(x,axis,0),axis=0))
        pair=m[1:]&m[:-1]
        values=[]
        for off in range(8):
            sel=dy[off::8][pair[off::8]]
            if len(sel):values.append(float(np.mean(sel)))
        if len(values)==8 and np.mean(values)>0:mod.append(max(values)/np.mean(values))
    if mod:stats["period8_peak"]=float(max(mod))
    return stats


def summary(rows):
    r={}
    for key in sorted({k for v in rows for k in v["metrics"]}):
        obs=[float(v["metrics"][key]) for v in rows if v["metrics"].get(key) is not None]
        if obs:r[key]=dict(n=len(obs),mean=float(np.mean(obs)),q=np.percentile(obs,[10,50,90]).tolist())
    return r

def main():
    cv2.setNumThreads(1)
    ix=get(DATA/"index.json")
    allrows={}
    for role in ["train","tune","sim-train","sim-tune"]:
        rows=[]
        if role.startswith("sim-"):
            for path in sorted((DATA/role).glob("*.npz")):
                with np.load(path,allow_pickle=False) as d:
                    v=metrics(d["gray"],edges(d["labels"]),d["valid"],d["weak"])
                rows.append(dict(key=path.stem,metrics=v))
        else:
            for a,r in zip(np.load(DATA/(role+".npy")),ix[role],strict=True):
                rows.append(dict(key=r["tile"],source=r["key"],doi=r["doi"],metrics=metrics(*a)))
        allrows[role]=dict(n=len(rows),summary=summary(rows),rows=rows)
        print(role,len(rows),flush=True)
    put(OUT/"domain.json",dict(inputs=signature([HERE/"domain.py",DATA/"manifest.json"]),groups=allrows))


if __name__=="__main__":main()
