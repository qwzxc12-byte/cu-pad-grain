"""Only 1px visible marks and their support, never inferred real instance targets."""
from pathlib import Path
import sys,os
os.environ["CUBLAS_WORKSPACE_CONFIG"]=":4096:8"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from common import *
from learn import (settings,normalize,torch,F,pack,augment,supervised,update,cv2,perf_counter,process_memory,
                   atomic_save,reload,save_snapshot,resume,environment,validate)
from models import LocalNet
from v36.upsample import Twice
from v35.pools import images
import torch.nn as nn
import numpy as np
from scipy.ndimage import distance_transform_edt
from functools import lru_cache

REAL=OUT/"v36/real"
META=get(DATA/"index.json")
MODES=("A","B","C","D","E","G","V")
EXTRA=("E","G","V")
TEAM=("A","E","G","V")
HEADS=dict(A=[0],B=[0,1],C=[0,2],D=[0,3,4,5,6],E=[0,2,3,4,5,6],
           G=[0,2,3,4,5,6,7],V=[0,2,3,4,5,6,7,8])
LR=.0006


def key(mode,seed):
    return f"photo-{mode}-s{seed}"


def configure(seed):
    settings(seed)
    torch.use_deterministic_algorithms(True)


class Photo(LocalNet):
    def __init__(self):
        super().__init__("hybrid")
        first=self.head
        self.head=nn.Conv2d(24,9,1)
        with torch.no_grad():
            self.head.weight[:1].copy_(first.weight)
            self.head.bias[:1].copy_(first.bias)

    def features(self,x):
        if not self.training or not x.is_cuda:return super().features(x)
        m={}
        for i,op in enumerate(self.enc):
            x=op(x if not i else F.max_pool2d(x,2))
            m[i,0]=x
        m[3,0]=self.mid(m[3,0])
        for k,op in self.up.items():
            i,j=map(int,k)
            m[i,j]=op(torch.cat([m[i,0],Twice.apply(m[i+1,j-1])],1))
        return m


def prepare(arr):
    if arr.shape[1:]!=(4,192,192):raise ValueError("Expected train layout")
    if (arr[:,1]>arr[:,2]).any() or (arr[:,3]>arr[:,1]).any():raise ValueError("Line outside valid mask")
    data=pack(arr)
    aux=[]
    for _,b,v,w in arr:
        dist=distance_transform_edt(b==0) if b.any()else np.full(b.shape,1.e5)
        unknown=distance_transform_edt(np.pad(v>0,1))[1:-1,1:-1]
        ok_i=((dist<=2)|(unknown>2))&(v>0)
        ok_d=(unknown>np.minimum(dist,12))&(v>0)
        aux.append(np.stack([(dist>2)&(v>0),ok_i,np.minimum(dist,12)/12.,ok_d]))
    return np.concatenate([data,np.array(aux,"f")],axis=1)


def lines(b,v):
    ys=[]
    masks=[]
    for n in (3,9):
        for shape,pad in (((1,n),(0,n//2)),((n,1),(n//2,0))):
            ys.append(F.max_pool2d(b,shape,1,pad))
            masks.append((F.avg_pool2d(v,shape,1,pad,count_include_pad=True)>.999999).float())
    return torch.cat(ys,1),torch.cat(masks,1)


def objective(y,batch,mode):
    if mode not in MODES:raise KeyError(mode)
    p=y.float().clamp(1.e-6,1-1.e-6)
    _,b,v,w,soft,interior,ok_i,d,ok_d=batch.split(1,1)
    def masked(x,m):return (x*m).sum()/m.sum().clamp_min(1.)
    def binary(t,s,m):return masked(F.binary_cross_entropy(s,t,reduction="none"),m)
    main=supervised(p[:,:1],batch[:,:5])
    aux={}
    if mode=="B":aux["interior"]=.35*binary(interior,p[:,1:2],ok_i)
    if mode in ("C",*EXTRA):
        loss=F.smooth_l1_loss(p[:,2:3],d,reduction="none",beta=.1)
        aux["distance"]=.6*masked(loss,ok_d)
    if mode in ("D",*EXTRA):
        positive,mask=lines(b,v)
        values=F.binary_cross_entropy(p[:,3:7],positive,reduction="none")
        aux["spans"]=.5*((values*mask).sum((0,2,3))/mask.sum((0,2,3)).clamp_min(1.)).mean()
    if mode in ("G","V"):
        aux["error"]=.25*binary((p[:,:1].detach()-soft).abs(),p[:,7:8],v)
    if mode=="V":aux["weakness"]=.35*binary(w,p[:,8:9],b*v)
    return main+sum(aux.values()),dict(boundary=main,**aux)


class Fit:
    def __init__(self,mode,seed):
        configure(seed)
        self.m=Photo().cuda().to(memory_format=torch.channels_last)
        self.mode=mode
        self.seed=seed
        self.opt=torch.optim.AdamW(self.m.parameters(),lr=LR,weight_decay=.005,foreach=False)
        self.sched=torch.optim.lr_scheduler.CosineAnnealingLR(self.opt,T_max=32,eta_min=.06*LR)

    def epoch(self,arr,ep,limit=0):
        self.m.train()
        vals=augment(images(arr,self.seed,ep),self.seed,ep)
        losses=[]
        for t in torch.from_numpy(vals).split(4):
            if limit and len(losses)>=limit:break
            self.opt.zero_grad(set_to_none=True)
            b=t.cuda()
            with torch.autocast("cuda",dtype=torch.bfloat16):
                p=self.m(normalize(b[:,:1]))
            loss,parts=objective(p,b,self.mode)
            update(loss,self.m,self.opt)
            losses.append(torch.stack([loss.detach(),*(x.detach()for x in parts.values())]))
        self.sched.step()
        v=torch.stack(losses).mean(0).cpu().numpy()
        if not np.isfinite(v).all():raise ValueError("Nonfinite loss")
        return dict(zip(["loss",*parts],map(float,v)))


def check_cpu():
    configure(SEEDS[0])
    img=np.zeros((2,4,192,192),"u1")
    img[:,2]=1
    img[:,1,:,90]=1
    img[:,3,:55,90]=1
    img[:,2,40,92]=0
    sample=prepare(img)
    assert sample[0,6,40,93]==0 and sample[0,6,40,91]==1 and sample[0,6,40,90]==1
    assert sample[0,8,40,89]==1 and sample[0,8,40,91]==0
    assert not sample[0,5,42,92] and sample[0,5,42,93]
    for j in range(4):
        tr=np.rot90(img,j,axes=(2,3))[:,:,:,::-1].copy()
        assert np.array_equal(prepare(tr),np.rot90(sample,j,axes=(2,3))[:,:,:,::-1])
    x=torch.from_numpy(sample)
    b=x[:,1:2];v=x[:,2:3]
    z,m=lines(b,v)
    assert m[0,0,40,91]==0 and m[0,0,40,90]==1
    assert m[0,3,2,92]==0 and m[0,3,4,92]==1
    assert z[0,2,40,94] and not z[0,2,40,95]
    assert z[0,1,50,90] and not z[0,1,50,91]
    for mode in MODES:
        a=torch.randn(2,9,192,192,requires_grad=True)
        loss,parts=objective(a.sigmoid(),x,mode)
        loss.backward()
        used=torch.nonzero(a.grad.abs().sum((0,2,3))).flatten().tolist()
        assert used==HEADS[mode]
        assert torch.isfinite(a.grad).all()and not a.grad[0,:,40,92].any()
        if mode=="V":
            assert not a.grad[0,8,:,0].any()
            assert not a.grad[0,3,40,91]and not a.grad[0,5,40,90]
    t=torch.from_numpy(np.random.default_rng(47).normal(size=(1,1,192,192)).astype("f"))
    torch.manual_seed(SEEDS[0])
    standard=LocalNet("hybrid").eval()
    torch.manual_seed(SEEDS[0])
    q=Photo().eval()
    with torch.inference_mode():
        error=float((standard(t)-q(t)[:,:1]).abs().max())
        assert error<2.e-6
    print("Real masks, 7 objectives, 9 gradient channels and shared initialization OK",error,flush=True)


def load_model(root,device):
    meta=get(root/"run.json")
    configure(meta["cfg"]["seed"])
    p=root/"model.pt"
    assert meta["sha256"]==sha(p)
    z=reload(p)
    assert z["cfg"]==meta["cfg"] and z["epoch"]==meta["epoch"] and z["cut"]==meta["dev"]["cut"]
    m=Photo()
    m.load_state_dict(z["model"],strict=True)
    return m.eval().to(device,memory_format=torch.channels_last),z["cut"]


if __name__=="__main__":check_cpu()
