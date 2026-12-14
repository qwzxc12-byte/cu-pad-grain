from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v36.multi import *
from learn import save_snapshot,resume
from grain_links import link_scores
from v36.upsample import LocalLinks
from functools import partial
import gc,traceback


def same(m,n):
    for k,t in m.state_dict().items():
        assert torch.equal(t,n.state_dict()[k]),(k,float((t-n.state_dict()[k]).abs().max()))


def smoke():
    configure(47)
    e=environment()
    print(e,flush=True)
    fast="--fast"in sys.argv
    job=partial(Fit,engine=LocalLinks if fast else GrainLinks)
    path=BASE/("fast" if fast else "smoke")
    path.mkdir(parents=True,exist_ok=True)
    data=np.load(STORE,mmap_mode="r",allow_pickle=False)
    assert sha(STORE)==get(BASE/"train.json")["sha256"]
    assert data.shape==(N,len(COLUMNS),256,384)
    x=torch.from_numpy(data[:4].copy()).to("cuda",dtype=torch.float32)
    for a in TAGS:
        z=torch.randn((4,OUTCH,256,384),device="cuda",requires_grad=True)
        loss,terms=objective(z,x,a)
        loss.backward()
        used=torch.nonzero(z.grad.abs().sum((0,2,3))).flatten().tolist()
        assert used==HEADS[a],(a,used)
        assert torch.isfinite(loss) and torch.isfinite(z.grad).all()
        print("grad",a,used,flush=True)
    del z,loss,terms,x
    parent0,h=parent(SEEDS[0])
    orig=GrainLinks()
    orig.load_state_dict(reload(parent0)["links"])
    initial=initialize("T",SEEDS[0])
    pic=data[0,0]
    raw=probability(initial,pic)
    base=link_scores(orig,pic)
    err=float(np.max(np.abs(base-raw[:8])))
    assert err<1.e-5,err
    del orig,initial
    a=job("T",SEEDS[0],.0003,16)
    a.epoch(data,1,limit=4)
    r={"cfg":{"tag":"smoke-T"},"epoch":1}
    save_snapshot(path/"resume.pt",a.net,a.optim,a.sched,r,a.extra())
    la=a.epoch(data,2,limit=6)
    b=job("T",SEEDS[0],.0003,16)
    nr,extra=resume(path/"resume.pt",b.net,b.optim,b.sched,r["cfg"])
    b.recover(extra)
    lb=b.epoch(data,2,limit=6)
    assert nr==r and la==lb and b.ema.updates==a.ema.updates==10,(la,lb)
    same(a.net,b.net);same(a.ema.model,b.ema.model)
    print("Exact optimization and moving average resume OK. Parent max probability drift",err,flush=True)
    y=probability(a.ema.model,np.array(data[7,0]))
    assert y.shape==(13,256,384)
    del a,b,extra
    gc.collect();torch.cuda.empty_cache()
    times={}
    for arm in ("A","E","T"):
        a=job(arm,SEEDS[0],.0003,16)
        a.epoch(data,1,limit=2)
        torch.cuda.reset_peak_memory_stats()
        t=perf_counter()
        v=a.epoch(data,2,limit=20)
        t=perf_counter()-t
        times[arm]=dict(loss=v,seconds=t,projected_epoch_s=t*9,peak_mib=torch.cuda.max_memory_allocated()/2**20)
        print("20-batch",arm,times[arm],flush=True)
        del a
    put(path/"result.json",dict(time=now(),environment=e,inputs=signature([Path(__file__).resolve(),HERE/"v36/multi.py",
                      HERE/"v36/targets.py",HERE/"v36/upsample.py",BASE/"train.json"]),parent_drift=err,resume=True,times=times))


if __name__=="__main__":
    try:smoke()
    except Exception:
        log(BASE/"smoke/errors.jsonl",dict(at=now(),error=traceback.format_exc()))
        raise
