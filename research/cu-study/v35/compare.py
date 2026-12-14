"""Diagnose GPU replay precision on a fixed data stream and training seed."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v35.study import *
from learn import start,fit_epoch,augment

def main():
    s=SEEDS[1]
    t=Experiment("hybrid","supervised",s)
    data=pools.labeled(100)
    v=augment(data[np.random.default_rng([s,1,57]).permutation(len(data))],s,1)
    other=pools.epoch_data(t.mode,s,1,100)
    print("input",v.shape,np.max(np.abs(v-other)),np.array_equal(v,other))
    del v,other
    base=None
    for k in range(4):
        if k<2:
            m,opt,sched=start(t.arch,s,t.lr)
        else:
            job=Job(t)
            m,opt,sched=job.m,job.opt,job.sched
        first=digest(b"".join(x.detach().cpu().numpy().tobytes()for x in m.parameters()))
        if k<2:
            loss=fit_epoch(m,opt,sched,data,s,1)
        else:
            loss=job.epoch(1)["loss"]
        state=torch.cat([x.detach().reshape(-1) for x in m.parameters()]).cpu()
        print(k,"start",first[:12],"loss",loss,flush=True)
        if base is None:base=state
        diff=(state-base).abs()
        print("max",diff.max().item(),"avg",diff.mean().item(),"L2",float(diff.norm()/base.norm()))
        del m,opt,sched
        if k>1:job.close()


if __name__=="__main__":main()
