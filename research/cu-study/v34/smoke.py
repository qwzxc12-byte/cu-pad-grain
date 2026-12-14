"""One update on training data only, one architecture at a time."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from common import *
import torch
import numpy as np
from models import ARCHS, build, normalize
import gc, time

torch.set_num_threads(2)
torch.backends.cudnn.benchmark=False
sample=np.load(DATA/"train.npy",mmap_mode="r")[:4]
record={}
place=OUT/"v34"
place.mkdir(exist_ok=True)
print(torch.cuda.get_device_name(),torch.__version__,torch.cuda.mem_get_info(),flush=True)


def smoke(name,b):
    torch.manual_seed(SEEDS[0])
    torch.cuda.reset_peak_memory_stats()
    t=time.perf_counter()
    m=build(name).cuda().to(memory_format=torch.channels_last)
    opt=torch.optim.AdamW(m.parameters(),lr=.0006,foreach=False)
    img=torch.tensor(sample[:b,0:1],device="cuda").float()/255
    y=torch.tensor(sample[:b,1:2],device="cuda").float()
    for i in range(2):
        opt.zero_grad(set_to_none=True)
        with torch.autocast("cuda",dtype=torch.bfloat16):
            p=m(normalize(img))
        assert p.shape==y.shape and torch.isfinite(p).all()
        loss=((p.float()-y)**2).mean()
        loss.backward()
        norm=torch.nn.utils.clip_grad_norm_(m.parameters(),3.,error_if_nonfinite=True)
        opt.step()
    torch.cuda.synchronize()
    assert float(norm)>0
    return dict(arch=name,batch=b,params=sum(v.numel() for v in m.parameters()),
                memory_mib=torch.cuda.max_memory_allocated()/2**20,seconds=time.perf_counter()-t,good=True)


for name in ARCHS:
    for batch in [4,2,1]:
        gc.collect()
        torch.cuda.empty_cache()
        try:
            item=smoke(name,batch)
        except Exception as e:
            item=dict(arch=name,batch=batch,good=False,error=str(e)[:380])
        record[name+str(batch)]=item
        put(place/"smoke.json",record)
        print(item,flush=True)
        if item["good"]:break
