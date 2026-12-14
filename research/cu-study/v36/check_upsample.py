"""Check the fixed bilinear Jacobian at corners, borders, small and full shapes."""
from pathlib import Path
import sys,os
os.environ["CUBLAS_WORKSPACE_CONFIG"]=":4096:8"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v36.multi import *
from v36.upsample import *
from copy import deepcopy

def audit():
    configure(3482)
    stats=[]
    assert torch.autograd.gradcheck(Twice.apply,torch.randn(1,2,5,3,dtype=torch.double,requires_grad=True))
    for h,w in [(1,1),(1,5),(4,1),(5,7),(32,48),(128,192)]:
        for dtype in [torch.float32,torch.bfloat16]:
            t=torch.randn(2,5,h,w,dtype=dtype,device="cuda").contiguous(memory_format=torch.channels_last).requires_grad_()
            r=t.detach().cpu().double().requires_grad_()
            y=Twice.apply(t)
            q=F.interpolate(r,scale_factor=2,mode="bilinear",align_corners=False)
            g=torch.randn_like(y)
            a=torch.autograd.grad(y,t,g)[0]
            b=torch.autograd.grad(q,r,g.double().cpu())[0]
            for v,ref in [(y,q),(a,b)]:
                torch.testing.assert_close(v.double().cpu(),ref,atol=1.e-6 if dtype==torch.float32 else .001,rtol=1.e-6 if dtype==torch.float32 else .005)
            stats.append(dict(h=h,w=w,dtype=str(dtype),fwd=float((y.detach().double().cpu()-q.detach()).abs().max()),bwd=float((a.double().cpu()-b).abs().max())))
    x=torch.randn((2,1,32,64),device="cuda")*20.+120.
    orig=GrainLinks().cuda()
    fast=LocalLinks().cuda()
    fast.load_state_dict(orig.state_dict())
    o=orig(x);c=fast(x);g=torch.randn_like(o)
    o.backward(g);c.backward(g)
    drift=float((o-c).abs().max().detach())
    rel=max(float((u.grad-v.grad).norm()/u.grad.norm().clamp_min(1.e-8))for u,v in zip(orig.parameters(),fast.parameters()))
    print("Bilinear checks",len(stats),"network FP32 forward peak",drift,"largest relative gradient L2",rel,flush=True)
    assert drift<2.e-5 and rel<.0005
    data=np.load(STORE,mmap_mode="r",allow_pickle=False)
    times={}
    for tag in ("A","E","T"):
        a=Fit(tag,SEEDS[0],.0003,16,engine=LocalLinks)
        a.epoch(data,1,limit=2)
        torch.cuda.reset_peak_memory_stats()
        t=perf_counter()
        v=a.epoch(data,2,limit=20)
        t=perf_counter()-t
        times[tag]=dict(loss=v,seconds=t,projected_epoch_s=t*9,peak_mib=torch.cuda.max_memory_allocated()/2**20)
        print("20-batch",tag,times[tag],flush=True)
        del a
    put(BASE/"smoke/upsample.json",dict(stats=stats,peak=drift,gradient=rel,elapsed=times,
        inputs=signature([HERE/"v36/upsample.py",Path(__file__).resolve()])))

if __name__=="__main__":audit()
