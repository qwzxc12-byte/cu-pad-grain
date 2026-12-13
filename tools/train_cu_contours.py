"""Train native contrast head using the same tile manifest and masks as the real decoder."""
import argparse
from pathlib import Path
import sys
import time
import cv2
import numpy as np
from scipy import ndimage
import torch
from torch.nn import functional as F

sys.path.insert(0, str(Path(__file__).resolve().parent))
from grain_contours import CuContours, contours
from grain_links import LinkAverage
from train_cu_interfaces import training_examples
from train_cu_decoder import tolerant_loss, ADD_SHA
from grain_nn import read_gray


def training_arrays(work, control=False):
    data=[]
    for tile, doi, raw, contrast, masks in training_examples(work, control):
        target, valid, weak = masks
        dist = ndimage.distance_transform_edt(~target)
        near = ndimage.distance_transform_edt(~weak) < 2.25
        soft = np.exp(-.5*(dist/1.18)**2)
        interior = np.minimum(dist/8, 1.)
        h,w = target.shape
        x = np.pad(raw, ((0,192-h),(0,192-w)), mode='reflect')
        z = np.pad(np.stack([target, valid, weak, soft, near, interior]), ((0,0),(0,192-h),(0,192-w)))
        data.append(np.concatenate([x[None],z]).astype(np.float32))
    return np.stack(data)


def augmentation(batch, rng):
    out=[]
    for sample in batch:
        a = np.rot90(sample, rng.integers(4), axes=(1,2))
        if rng.random()<.5:a=a[:,:,::-1]
        a=a.copy()
        x=a[0]
        if rng.random()<.3:
            x[:]=cv2.GaussianBlur(x,(7,7),rng.uniform(.35,1.2))
        if rng.random()<.24:
            x[:]=255.-x
        if rng.random()<.45:
            avg=cv2.GaussianBlur(x,(21,21),rng.uniform(2.5,7))
            x[:]=avg+(x-avg)*rng.uniform(.5,1.5)
        x[:]=(x-x.mean())*rng.uniform(.7,1.45)+x.mean()+rng.uniform(-18,18)
        if rng.random()<.4:
            x+=rng.normal(size=x.shape).astype('f')*rng.uniform(.1,5.)
        if rng.random()<.25:
            x+=rng.normal(size=(1,192)).astype('f')*rng.uniform(.1,2.5)
        np.clip(x,0.,255.,out=x)
        out.append(a)
    return np.stack(out)


def train(work, dest, epochs, seed, control, weak):
    cv2.setNumThreads(1)
    start=time.monotonic()
    torch.manual_seed(seed)
    torch.backends.cudnn.benchmark=False
    torch.backends.cudnn.deterministic=True
    rng=np.random.default_rng(seed)
    padding=np.random.default_rng(seed+1)
    records=training_arrays(work,control)
    dest.mkdir(exist_ok=False, parents=True)
    print("training",records.shape,"epochs",epochs,seed,weak,flush=True)
    model=CuContours().to('cuda',memory_format=torch.channels_last)
    smooth=LinkAverage(model)
    optimizer=torch.optim.AdamW(model.parameters(),lr=.00145,weight_decay=.005)
    scheduler=torch.optim.lr_scheduler.CosineAnnealingLR(optimizer,T_max=epochs,eta_min=.000085)
    history=[]
    for ep in range(1,epochs+1):
        order=np.arange(len(records))
        if control:order=np.r_[order,padding.integers(0,len(records),27)]
        order=rng.permutation(order)
        losses=[]
        for step in range(0,len(order),8):
            batch=augmentation(records[order[step:step+8]],rng)
            x,target,valid,faint,soft,near,dist=torch.from_numpy(batch).cuda().split(1,1)
            optimizer.zero_grad(set_to_none=True)
            with torch.autocast('cuda',dtype=torch.bfloat16):
                logits=model(x.contiguous())
            line,center,deep=logits.float().split(1,1)
            def bce(score,label,boost,scale):
                value=F.binary_cross_entropy_with_logits(score,label,reduction='none',pos_weight=x.new_tensor(boost))
                return (value*valid*scale).sum()/(valid*scale).sum().clamp_min(1.)
            p=line.sigmoid()
            dice=1-(2*(p*soft*valid).sum()+1)/((valid*(p+soft)).sum()+1)
            loss=(bce(line,soft,2.,1+weak*near) + .7*bce(center,target,6.,1+weak*faint)
                  + .45*((deep.sigmoid()-dist).abs()*valid).sum()/valid.sum().clamp_min(1)
                  + .65*dice + .5*tolerant_loss(p,target,valid,faint))
            loss.backward()
            torch.nn.utils.clip_grad_norm_(model.parameters(),4.,error_if_nonfinite=True)
            optimizer.step()
            smooth.add(model)
            losses.append(float(loss.detach()))
        scheduler.step()
        history.append(float(np.mean(losses)))
        if ep in (1,8,16,32,48,64,epochs):
            print(ep,'loss',round(history[-1],5),'s',round(time.monotonic()-start,1),flush=True)
            torch.save(dict(weights=smooth.model.state_dict(),history=history,seed=seed,epoch=ep,
                       control=control,weak=weak,source=None if control else ADD_SHA),dest/f'epoch-{ep}.pt')


def validation(work, dest, cache, epochs):
    cache.mkdir(exist_ok=True, parents=True)
    from audit_public_boundaries import load_split
    from train_cu_decoder import PAPER
    orig=load_split(PAPER,work,'tune')
    fields=orig.field_sets('tune')
    model=CuContours().cuda()
    now=time.monotonic()
    for ep in epochs:
        model.load_state_dict(torch.load(dest/f'epoch-{ep}.pt',map_location='cpu',weights_only=True)['weights'])
        for i,f in enumerate(fields):
            raw = read_gray(orig.ROOT/'fields'/f['key']/'input'/'image.pgm')
            prob=contours(model,raw)
            np.save(cache/f'{dest.name}-{ep}-{i}.npy',prob,allow_pickle=False)
            if i==0:print(ep,'quantiles',np.round(np.percentile(prob,[50,75,90,95,99]),3),flush=True)
        print(ep,'validated',round(time.monotonic()-now,1),flush=True)

if __name__=='__main__':
    p=argparse.ArgumentParser()
    p.add_argument('--staging', type=Path, required=True)
    p.add_argument('--output', type=Path, required=True)
    p.add_argument('--cache', type=Path)
    p.add_argument('--seed',type=int,default=20261201)
    p.add_argument('--epochs',type=int,default=80)
    p.add_argument('--control',action='store_true')
    p.add_argument('--weak',type=float,default=.65)
    p.add_argument('--dev',nargs='+',type=int)
    p.add_argument('--skip',action='store_true')
    a=p.parse_args()
    path=a.output
    if a.dev and (not a.cache or not set(a.dev) <= {1,8,16,32,48,64,a.epochs}):
        p.error('Supply a cache directory and available validation epochs')
    if not 1 <= a.epochs <= 250 or not 0. <= a.weak <= 5.:
        p.error('Invalid contour training parameters')
    if not a.skip:train(a.staging,path,a.epochs,a.seed,a.control,a.weak)
    if a.dev:validation(a.staging,path,a.cache,a.dev)
