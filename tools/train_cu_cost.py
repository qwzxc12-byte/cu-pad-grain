"""Fit the 0.4.33 contact classifier on 720 public synthetic training fields only."""
import argparse
from pathlib import Path
import sys
import time

import numpy as np
import torch
from torch import nn as net
from torch.nn import functional as F

sys.path.insert(0, str(Path(__file__).resolve().parent))
from grain_links import GrainLinks, link_scores, _cores, _contacts
from train_cu_links import data, digest, PARENTS, DEVELOPMENT_SHA
from grain_nn import json_read, json_write, read_gray, labeled_region
from cu_affinity import group_regions, variables


def retrieve(folder, row):
    if row["split"] != "train":
        raise ValueError("Training records required")
    return np.load(folder/(row["id"]+".npy"), allow_pickle=False)


def prepare(roi, scores, cfg):
    base = roi.astype(np.uint32)
    cores = _cores(base, scores, **cfg)
    return cores, _contacts(cores, base, scores)


def labels(cores, truth, valid):
    width=int(truth.max())+1
    active=valid & (cores>0) & (truth>0)
    pairs,overlap=np.unique(cores[active].astype(np.int64)*width+truth[active],return_counts=True)
    u,v=np.divmod(pairs,width)
    def winner(look):
        n=len(look)
        counts=np.bincount(look[u],weights=overlap,minlength=n)
        merged,idx=np.unique(look[u]*width+v,return_inverse=True)
        totals=np.bincount(idx,weights=overlap)
        src,ids=np.divmod(merged,width)
        peaks=np.zeros(n)
        np.maximum.at(peaks,src,totals)
        dominant=np.zeros(n,dtype=np.int64)
        best=totals==peaks[src]
        dominant[src[best]]=ids[best]
        return dominant,peaks/np.maximum(counts,1.)
    return winner


def train_samples(row,name,cfg):
    roi,valid,truth=labeled_region(row)
    cores,contacts=prepare(roi,retrieve(name,row),cfg)
    winner=labels(cores,truth,valid)
    saved=[]
    seen=set()
    def receive(lookup,step,a,b,cols,area):
        if step not in (0,1,3,6):return
        grain,pure=winner(lookup)
        good=(pure[a]>=.60)&(pure[b]>=.60)
        if not np.any(good):return
        picked=[]
        for j in np.flatnonzero(good):
            tag=(a[j],b[j],area[a[j]],area[b[j]])
            if tag not in seen:
                seen.add(tag)
                picked.append(j)
        if not picked:return
        feat=variables(a,b,cols,area)[picked]
        xa,xb=a[picked],b[picked]
        target=grain[xa]!=grain[xb]
        confidence=np.minimum(pure[xa],pure[xb])
        saved.append(np.column_stack((feat,target,confidence)).astype('f'))
    group_regions(cores,contacts,collect=receive)
    return np.concatenate(saved) if saved else None


def collect_data(name,output,previous):
    now=time.monotonic()
    fitting, _ = data(previous)
    records=[]
    for i,row in enumerate(fitting):
        if row['split']!='train':raise ValueError("Unexpected sample")
        cfg=dict(core=[.025,.05,.085][i%3],singleton=[.35,.5,.42][i%3])
        parts=train_samples(row,name,cfg)
        if parts is not None:records.append(parts)
        if (i+1)%60==0:
            print(i+1,sum(map(len,records)),round(time.monotonic()-now,1),flush=True)
    matrix=np.concatenate(records)
    print(matrix.shape,'diff',matrix[:,-2].mean(),'pure',matrix[:,-1].mean(),flush=True)
    np.save(output,matrix,allow_pickle=False)


def fit(values,seed):
    now=time.monotonic()
    center=values[:,:-2].mean(axis=0,dtype='d').astype('f')
    scale=values[:,:-2].std(axis=0,dtype='d').clip(.025).astype('f')
    arr = values[:, :-2].copy()
    arr -= center
    arr /= scale
    np.clip(arr, -5, 5, out=arr)
    x = torch.from_numpy(arr)
    y=torch.from_numpy(values[:,-2].copy())
    c=torch.from_numpy(values[:,-1].copy())
    torch.set_num_threads(2)
    torch.manual_seed(seed)
    model=net.Sequential(net.Linear(x.shape[1],32),net.SiLU(),net.Linear(32,16),net.SiLU(),net.Linear(16,1))
    opt=torch.optim.AdamW(model.parameters(),lr=.006)
    scheduler=torch.optim.lr_scheduler.CosineAnnealingLR(opt,T_max=12,eta_min=.0008)
    for i in range(12):
        loss_sum=0.
        for ids in torch.randperm(len(y)).split(4096):
            pred=model(x[ids])[:,0]
            loss=F.binary_cross_entropy_with_logits(pred,y[ids],weight=c[ids])
            opt.zero_grad(set_to_none=True)
            loss.backward()
            opt.step()
            loss_sum+=float(loss.detach())*len(ids)
        scheduler.step()
        if (i+1)%3==0:print(i+1,'train BCE',loss_sum/len(y),round(time.monotonic()-now,1),flush=True)
    weights=[(m.weight.detach().numpy(),m.bias.detach().numpy()) for m in model if isinstance(m,net.Linear)]
    return (center,scale,weights)


def serialize(params):
    center,scale,layers=params
    return dict(center=center.tolist(),scale=scale.tolist(),layers=[[w.tolist(),b.tolist()] for w,b in layers])


def run(work, previous, name):
    folder = work/name
    selection = json_read(folder/"selection.json")
    path = folder/("links-%d.pt"%selection["winner"])
    ckpt = torch.load(path, weights_only=True, map_location="cpu")
    if (ckpt["dev"] != DEVELOPMENT_SHA or ckpt["parent"] != PARENTS[selection["seed"]]
            or ckpt["seed"] != selection["seed"] or ckpt["epoch"] != selection["winner"]):
        raise ValueError("Invalid link checkpoint")
    head = GrainLinks()
    head.load_state_dict(ckpt["links"])
    head.eval().cuda()
    cache = work/"synth"/name
    output = work/"synth-fit"/name
    dest = output/"parameters.json"
    if dest.exists():
        raise FileExistsError(dest)
    output.mkdir(exist_ok=True, parents=True)
    cache.mkdir(exist_ok=True, parents=True)
    signature = cache/"head.sha"
    if not signature.exists():
        if any(cache.iterdir()):
            raise ValueError("Unverified score cache")
        signature.write_text(digest(path))
    if signature.read_text() != digest(path):
        raise ValueError("Score cache mismatch")
    for row in data(previous)[0]:
        if row["split"] != "train":
            raise ValueError("Wrong field role")
        file = cache/(row["id"]+".npy")
        if not file.exists():
            np.save(file, link_scores(head, read_gray(row["path"]/"image.pgm")), allow_pickle=False)
    matrix = output/"examples.npy"
    if not matrix.is_file():
        collect_data(cache, matrix, previous)
    params = fit(np.load(matrix, allow_pickle=False, mmap_mode="r"), selection["seed"])
    json_write(dest, serialize(params))


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--work", type=Path, default=Path("target/runtime/study33"))
    cli.add_argument("--previous", type=Path, default=Path("target/verification-0.4.32"))
    cli.add_argument("name", choices=["linksB", "linksB2", "linksB3"])
    args = cli.parse_args()
    run(args.work, args.previous, args.name)
