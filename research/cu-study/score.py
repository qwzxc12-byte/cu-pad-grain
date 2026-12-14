"""Shared lightweight watershed and pixel metrics. Tuning imports development folders only."""
from pathlib import Path
import sys, os
sys.path.insert(0,str(Path(__file__).resolve().parent))
from common import *
from collections import defaultdict
from time import perf_counter
import cv2
import numpy as np
from scipy import ndimage as ndi
from skimage.morphology import skeletonize
from skimage.segmentation import watershed
from grain_nn import label_boundaries, strict_boundary_f1

os.environ["CU_LABEL192_WORKSPACE"]=str((DATA/"labels").resolve())
from label192 import common192 as rule
CUTS=(.18,.30,.42)
DISK=lambda r: ((np.arange(-r,r+1)[:,None]**2+np.arange(-r,r+1)[None,:]**2)<=r*r)


def grow(p,roi,threshold):
    """Flood low-probability cores across a smoothed predicted surface. No reference masks used."""
    if not roi.any():
        return np.zeros(p.shape,"u4")
    surface=cv2.GaussianBlur(np.ascontiguousarray(p,np.float32),(5,5),.72)
    ids,_=ndi.label((surface<threshold)&roi)
    keep=np.bincount(ids.ravel())>=4
    keep[0]=False
    ids[~keep[ids]]=0
    if ids.any():
        out=watershed(surface,markers=ids,mask=roi)
    else:
        out=np.zeros(roi.shape,np.int32)
    if ((out==0)&roi).any():
        more,n=ndi.label((out==0)&roi)
        out[more>0]=out.max()+more[more>0]
    return out.astype(np.uint32)


def stats(edge,truth,valid,weak,core=None,full=False):
    if core is None:core=np.ones_like(valid)
    mask=valid&core
    base=rule.counts(edge,truth,valid,weak,core)
    obj=dict(counts=base.tolist(),unique=float(strict_boundary_f1(edge&mask,truth&mask)),
             **rule.metrics(base))
    if full:
        t=truth&valid
        p=edge&valid
        first=(p&core,t&core)
        counts=[np.count_nonzero(a & ndi.binary_dilation(b,structure=DISK(1))) for a,b in zip(first,(t,p))]
        obj["counts1"]=[int(counts[0]),int(first[0].sum()),int(counts[1]),int(first[1].sum()),0,0,0,0]
        obj["f1_1"]=rule.metrics(obj["counts1"])["f1"]
        obj["strong_hit"]=int(base[2]-base[4])
        obj["strong_n"]=int(base[3]-base[5])
        if p.any() and t.any() and all(x.any() for x in first):
            d=np.concatenate([ndi.distance_transform_edt(~b)[a] for a,b in zip(first,(t,p))])
            obj["distance_px"]=float(d.mean())
            obj["p95_distance_px"]=float(np.quantile(d,.95))
        else:
            obj["distance_px"]=obj["p95_distance_px"]=None
    return obj


def aggregate(items):
    groups=defaultdict(list)
    for r in items:
        groups[r["doi"]].append(r)
    papers={}
    for doi,rows in sorted(groups.items()):
        c=np.sum([r["counts"] for r in rows],axis=0)
        entry=rule.metrics(c)
        entry["unique"]=float(np.mean([r["unique"] for r in rows]))
        if "counts1" in rows[0]:
            entry["f1_1"]=rule.metrics(np.sum([r["counts1"] for r in rows],axis=0))["f1"]
            entry["strong_recall"]=float((c[2]-c[4])/(c[3]-c[5])) if c[3]>c[5] else None
            for k in ("distance_px","p95_distance_px"):
                valid=[r[k] for r in rows if r[k] is not None]
                entry[k]=float(np.mean(valid)) if valid else None
        papers[doi]=entry
    macro={}
    for key in next(iter(papers.values())):
        if key in ("reference","weak_reference","positives"):continue
        nums=[p[key] for p in papers.values() if p[key] is not None]
        macro[key]=float(np.mean(nums)) if nums else None
    macro["unique"]=float(np.mean([r["unique"] for r in items]))
    macro["quality"]=.5*macro["f1"]+.25*(macro["weak_recall"] or 0)+.25*macro["unique"]
    return dict(macro=macro,papers=papers,fields=items)


def quick(prob,arr,meta,cuts=CUTS):
    if len(prob)!=24 or not np.isfinite(prob).all():
        raise ValueError("Invalid development scores")
    choices=[]
    for cut in cuts:
        rows=[]
        for p,(_,truth,valid,weak),r in zip(prob,arr,meta,strict=True):
            labels=grow(p,np.ones_like(p,bool),cut)
            rows.append(dict(doi=r["doi"],key=r["tile"],
                             **stats(label_boundaries(labels),truth>0,valid>0,weak>0)))
        a=aggregate(rows)
        choices.append(dict(cut=cut,**a["macro"]))
    return sorted(choices,key=lambda s:(-s["quality"],-s["precision"],s["cut"]))


def allowed(a,b):
    return a["precision"]>=b["precision"]-.02 and a["unique"]>=b["unique"]-.01
