"""Offline training primitives common to architecture and supervision experiments."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parent))
from common import *
import random
import ctypes
from time import perf_counter
import platform
import gc
import torch
import cv2
import numpy as np
from scipy import ndimage as ndi
from torch.nn import functional as F
from models import normalize, build
from score import quick


def settings(seed):
    torch.manual_seed(seed)
    random.seed(seed)
    np.random.seed(seed)
    cv2.setNumThreads(1)
    torch.set_num_threads(2)
    torch.backends.cudnn.deterministic=True
    torch.backends.cudnn.benchmark=False
    torch.backends.cuda.matmul.allow_tf32=False
    torch.backends.cudnn.allow_tf32=False


def process_memory():
    if os.name!="nt":
        import resource
        return resource.getrusage(resource.RUSAGE_SELF).ru_maxrss/1024
    class Counters(ctypes.Structure):
        _fields_=[("size",ctypes.c_uint32),("faults",ctypes.c_uint32)]+[(f"m{i}",ctypes.c_size_t) for i in range(8)]
    info=Counters()
    handle=ctypes.c_void_p(-1)
    ok=ctypes.windll.psapi.GetProcessMemoryInfo(handle,ctypes.byref(info),ctypes.sizeof(info))
    if not ok:raise OSError("process counters")
    return info.m0/2**20


def environment():
    return dict(torch=str(torch.__version__),cuda=torch.version.cuda,device=torch.cuda.get_device_name(),
                gpu_mib=torch.cuda.get_device_properties(0).total_memory/2**20,
                python=platform.python_version(),numpy=np.__version__,opencv=cv2.__version__,
                runtime=sys.executable.split("dist")[-1])


def atomic_save(obj,p):
    tmp=p.with_suffix(".partial")
    with tmp.open("wb") as f:torch.save(obj,f)
    os.replace(tmp,p)


def reload(p,device="cpu"):
    return torch.load(p,map_location=device,weights_only=True)


def augment(a,seed,ep,style=False):
    rng=np.random.default_rng([seed,ep,101])
    result=[]
    for t in a:
        v=np.rot90(t,rng.integers(4),axes=(1,2))
        if rng.random()<.5:v=v[:,:,::-1]
        v=v.copy()
        x=v[0]
        if rng.random()<.25:x[:]=cv2.GaussianBlur(x,(5,5),rng.uniform(.4,1.1))
        if rng.random()<.25:x[:]=1-x
        x[:]=(x-x.mean())*rng.uniform(.72,1.35)+x.mean()+rng.uniform(-.06,.06)
        if rng.random()<.38:x+=rng.standard_normal(x.shape,dtype="f")*rng.uniform(.001,.018)
        if style:
            if rng.random()<.6:x+=rng.normal(size=(1,x.shape[-1]))*rng.uniform(0,.025)
            x+=cv2.resize(rng.normal(0,.05,(4,4)).astype("f"),x.shape[::-1],interpolation=cv2.INTER_CUBIC)
        np.clip(x,0,1,out=x)
        result.append(v)
    return np.stack(result)


def pack(img):
    soft=[]
    for m in img:
        # The mask remains binary for scoring. Only the supervised target is softened.
        t=m[1]!=0
        soft.append(np.exp(-.5*(ndi.distance_transform_edt(~t)/1.18)**2) if t.any()
                    else np.zeros_like(t))
    a=np.concatenate([img.astype("f"),np.stack(soft)[:,None].astype("f")],axis=1)
    a[:,0]/=255
    return a


def supervised(prob,batch,kind="default"):
    p=prob.float().clamp(1e-6,1-1e-6)
    _,truth,valid,weak,soft=batch.split(1,1)[:5]
    w=valid
    if kind=="weak":
        w=w*(1+1.5*F.max_pool2d(weak,5,1,2))
    if kind=="hard":soft=truth
    b=-2*soft*p.log()-(1-soft)*torch.log1p(-p)
    if kind=="focal":b=b*((1-p)*soft+p*(1-soft)).square()
    bce=(b*w).sum()/w.sum().clamp_min(1)
    hit=(p*soft*w).sum()
    dice=1-(2*hit+1)/(((p+soft)*w).sum()+1)
    if kind=="bce":return bce
    if kind=="dice":return dice
    if kind=="tversky":
        dice=1-(hit+1)/(hit+.35*(p*(1-soft)*w).sum()+.65*((1-p)*soft*w).sum()+1)
    return bce+.65*dice


@torch.inference_mode()
def validate(m,dev,rows):
    m.eval()
    vals=[]
    for i in range(0,len(dev),4):
        x=torch.tensor(dev[i:i+4,:1],device="cuda",dtype=torch.float32)/255
        p=m(normalize(x)).float()[:,0]
        vals.append(p.cpu().numpy())
    return quick(np.concatenate(vals),dev,rows)


def start(arch,seed,lr,epochs=32):
    gc.collect()
    torch.cuda.empty_cache()
    torch.cuda.reset_peak_memory_stats()
    settings(seed)
    m=build(arch).to("cuda",memory_format=torch.channels_last)
    opt=torch.optim.AdamW(m.parameters(),lr=lr,weight_decay=.005,foreach=False)
    sched=torch.optim.lr_scheduler.CosineAnnealingLR(opt,T_max=epochs,eta_min=.06*lr)
    return m,opt,sched


def update(loss,m,opt):
    loss.backward()
    torch.nn.utils.clip_grad_norm_(m.parameters(),max_norm=4.,error_if_nonfinite=True)
    opt.step()


def fit_epoch(m,opt,sched,arr,seed,ep,kind="default",style=False):
    m.train()
    ids=np.random.default_rng([seed,ep,57]).permutation(len(arr))
    vals=augment(arr[ids],seed,ep,style)
    losses=[]
    for batch in torch.from_numpy(vals).split(4):
        t=batch.cuda()
        opt.zero_grad(set_to_none=True)
        with torch.autocast("cuda",dtype=torch.bfloat16):
            probs=m(normalize(t[:,:1]))
        loss=supervised(probs,t,kind)
        update(loss,m,opt)
        losses.append(loss.detach())
    sched.step()
    return torch.stack(losses).mean().item()


def save_snapshot(path,m,opt,sched,run,extra=None):
    state=dict(model=m.state_dict(),optimizer=opt.state_dict(),sched=sched.state_dict(),
               cpu_rng=torch.get_rng_state(),gpu_rng=torch.cuda.get_rng_state(),run=run,extra=extra)
    atomic_save(state,path)
    put(path.with_suffix('.sha.json'),dict(sha256=sha(path)))


def resume(path,m,opt,sched,cfg):
    if sha(path)!=get(path.with_suffix('.sha.json'))["sha256"]:
        raise ValueError("Resume checksum mismatch")
    state=reload(path)
    if state["run"]["cfg"]!=cfg:
        raise ValueError("Run specification changed")
    m.load_state_dict(state["model"])
    opt.load_state_dict(state["optimizer"])
    sched.load_state_dict(state["sched"])
    torch.set_rng_state(state["cpu_rng"])
    torch.cuda.set_rng_state(state["gpu_rng"])
    return state["run"],state["extra"]
