"""Cheap objective, transfer, missing-label and deterministic replay checks before comparison."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v35.study import *
from v35.objectives import SINGLE
from v35.pools import verify,prepare_sim
from learn import start,fit_epoch
from v35.run import screen_jobs,primary_jobs,general_jobs,full_aux,sensitivity
from domain import edges

def close(job):
    job.close()
    gc.collect()
    torch.cuda.empty_cache()

def smoke():
    verify()
    assert torch.are_deterministic_algorithms_enabled()
    prepare_sim()
    inputs=training_signature()
    stats=[]
    ids=sorted(set(t.id for t in (primary_jobs()+screen_jobs()+general_jobs()+full_aux()+sensitivity())))
    assert len(ids)>150
    assert not any("test" in s for s in ids)
    print("base jobs",len(ids),flush=True)
    for n in BUDGETS:
        q=pools.real_ids(n)
        h,idx=pools.unlabeled(n)
        assert len(q)+len(h)==314
        assert not {f"hidden{i:03d}" for i in q}&set(idx)
        assert len({pools.INDEX["train"][j]["doi"] for j in q})>=3
        a=pools.labeled(n)
        assert (a[:,1]<=a[:,2]).all() and (a[:,3]<=a[:,1]).all()
    print("budgets OK",flush=True)
    joined=pools.sim()
    for i in (0,53,714):
        with np.load(DATA/"sim-train"/f"synthetic-{640000+i}.npz") as data:
            np.testing.assert_array_equal(joined[i,1],edges(data["labels"])&data["valid"])
    for mode in MIXED:
        a=pools.epoch_data(mode,SEEDS[0],2)
        assert a.shape==(136,5,192,192)
        assert ((a[:,3]<=a[:,1])&(a[:,1]<=a[:,2])&(a[:,1]<=a[:,4])).all()
    for t in ([Experiment("hybrid",m) for m in (*SINGLE,"teacher","mask","pseudo","uncertain","consistency","align","mixed","sim")]+
              [Experiment("ds",m) for m in ("deep","teacher","mask","align")]+
              [Experiment(a,"teacher") for a in ["attention","segformer"]]+[Experiment("r50","coco")]):
        print("smoke",t.id,flush=True)
        job=Job(t,smoke=True)
        data=job.epoch(8,steps=2)
        assert np.isfinite(data["loss"])
        if t.mode in SEMI:assert data["aux"]>0
        stats.append(dict(id=t.id,loss=data["loss"],max_mib=torch.cuda.max_memory_allocated()/2**20))
        close(job)
    # Verify exact correspondence to the existing 34 supervised trainer on the same data.
    s=SEEDS[1]
    task=Experiment("hybrid","supervised",s)
    m,opt,sched=start(task.arch,s,task.lr)
    v=fit_epoch(m,opt,sched,pools.labeled(100),s,1)
    ref={k:t.cpu().clone() for k,t in m.state_dict().items()}
    del m,opt,sched
    job=Job(task)
    r=job.epoch(1)
    comparison=max(float((ref[k]-q.detach().cpu()).abs().max())for k,q in job.m.state_dict().items())
    assert comparison<1e-6 and abs(v-r["loss"])<1e-6
    print("supervised correspondence",comparison,flush=True)
    close(job)
    # Re-run a second update from a snapshot in isolation, including student and teacher parameters.
    t=Experiment("hybrid","teacher",s,25)
    job=Job(t)
    cfg=dict(test="restore",seed=s)
    job.epoch(6,steps=2)
    f=D/"smoke"/"resume.pt"
    f.parent.mkdir(exist_ok=True)
    save_snapshot(f,job.m,job.opt,job.sched,dict(cfg=cfg,steps=job.step),job.teacher.state_dict())
    a=job.epoch(7,steps=2)
    ref={k:v.detach().clone() for k,v in job.m.state_dict().items()}
    old={k:v.detach().clone() for k,v in job.teacher.state_dict().items()}
    close(job)
    job=Job(t)
    row,params=resume(f,job.m,job.opt,job.sched,cfg)
    job.teacher.load_state_dict(params)
    job.step=row["steps"]
    b=job.epoch(7,steps=2)
    for gold,model in [(ref,job.m),(old,job.teacher)]:
        for k,val in model.state_dict().items():torch.testing.assert_close(gold[k],val,atol=1e-6,rtol=1e-6)
    assert abs(a["loss"]-b["loss"])<1e-6
    close(job)
    put(D/"smoke.json",dict(inputs=inputs,at=now(),cases=stats,restore=[a,b],matched=comparison,success=True))
    print("pass",len(stats),"checkpoints, teacher and objective equivalence",flush=True)


if __name__=="__main__":smoke()
