"""Check map alignment including masked support, and quantify photometric differences on training only."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v35 import pools
from common import *
from learn import augment
import cv2
import numpy as np
import gc

def transform(a,b):
    for f in range(2):
        for k in range(4):
            z=np.rot90(a,k,(1,2))
            if f:z=z[:,:,::-1]
            if np.array_equal(z[1:],b[1:]):return z
    raise ValueError("Augmentation moved a mask or changed an annotation")


def values(x,v,edge):
    smooth=cv2.GaussianBlur(x,(5,5),.85)
    g=np.hypot(cv2.Sobel(smooth,cv2.CV_32F,1,0),cv2.Sobel(smooth,cv2.CV_32F,0,1))*(255/8)
    return [float(((x<=0)|(x>=1))[v].mean()),float(np.mean(g[edge])) if edge.any() else None]


def run(mode):
    seed=SEEDS[0]
    ep=7
    fresh=pools.epoch_data(mode,seed,ep)
    src=[]
    if mode=="sim":
        original=pools.synth_samples(136,seed,ep)
        src=["synthetic"]*136
    else:
        original=pools.images(pools.labeled(100),seed,ep)
        src=["real"]*136
    if mode in ("mixed","lowmix","randomize","align","stylemix"):
        n=1 if mode=="lowmix" else 2
        chosen=[i for i in range(136) if i%4>=4-n]
        original[chosen]=pools.synth_samples(len(chosen),seed,ep)
        for i in chosen:src[i]="synthetic"
    records=[]
    for before,current,s in zip(original,fresh,src,strict=True):
        old=transform(before,current)
        v=current[2]>0
        edge=current[1]>0
        assert np.array_equal((current[3]>0)&edge,current[3]>0)
        assert np.array_equal(edge&v,edge)
        if not v.any():raise ValueError("Empty retained area")
        a,b=values(old[0],v,edge)
        c,d=values(current[0],v,edge)
        records.append(dict(source=s,clip_before=a,clip_after=c,gradient_before=b,gradient_after=d))
    stats={}
    for s in sorted(set(src)):
        group=[r for r in records if r["source"]==s]
        stats[s]=dict(n=len(group),**{k:float(np.mean([r[k] for r in group if r[k] is not None]))
                 for k in ["clip_before","clip_after","gradient_before","gradient_after"]})
    return stats


def main():
    cv2.setNumThreads(1)
    pools.verify()
    out={}
    for key in ("supervised","sim","mixed","lowmix","randomize","style","stylemix","align"):
        out[key]=run(key)
        print(key,"exact mask correspondences",sum(c["n"] for c in out[key].values()),flush=True)
        gc.collect()
    put(pools.D/"augmentation.json",dict(records=out,cycle=7,seed=SEEDS[0],
           inputs=signature([HERE/"v35/pools.py",HERE/"learn.py",HERE/"v35/check_augment.py",pools.D/"synthetic.json"])))


if __name__=="__main__":main()
