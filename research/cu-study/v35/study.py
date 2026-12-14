"""Serializable training loop. Validation uses only the original 24 development tiles."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from common import *
os.environ["CUBLAS_WORKSPACE_CONFIG"]=":4096:8"
from v35 import pools
from v35.pools import D,DRAW
from v35.objectives import *
from v35.encoders import build35,public_init,COCO_HASH,transfer
from learn import (settings,save_snapshot,resume,process_memory,atomic_save,reload,validate,
                   update,torch,normalize,perf_counter)
from predict import load_model,write_npz,batches,transform,invert
from dataclasses import dataclass,asdict
from functools import lru_cache
import copy
import gc
import traceback

torch.use_deterministic_algorithms(True)
ARCH=OUT/"v34"
RANK=get(ARCH/"summary.json")["rows"]
BUDGETS=(10,25,50,75,100)
LEDGER=D/"events.jsonl"
INPUTS=[HERE/("v35/"+s) for s in ["pools.py","objectives.py","encoders.py","study.py","plan.md","run.py"]]
INPUTS+=[HERE/p for p in ["learn.py","score.py","models.py","common.py","domain.py","predict.py"]]
INPUTS+=[pools.H/"lock.json",ARCH/"design.json",ARCH/"summary.json",DATA/"manifest.json",D/"synthetic.json"]


@lru_cache(None)
def training_signature():
    return signature(INPUTS)


@dataclass(frozen=True)
class Experiment:
    arch:str
    mode:str
    seed:int=SEEDS[0]
    pct:int=100
    draw:int=DRAW
    @property
    def source(self):
        return False  # New deterministic controls for all label fractions.
    @property
    def id(self):
        if self.source:
            return RANK[self.arch]["ids"][SEEDS.index(self.seed)]
        return f"{self.arch}-{self.mode}-p{self.pct}-d{self.draw}-s{self.seed}"
    @property
    def path(self):return (ARCH if self.source else D/"jobs")/self.id
    @property
    def lr(self):return RANK[self.arch]["rate"] if self.arch in RANK else .0006
    @property
    def dep(self):
        if self.mode in ("ssl","sslteacher"):return Experiment(self.arch,"mask",self.seed)
        if self.mode=="cocossl":return Experiment(self.arch,"coco-mask",self.seed)
        if self.mode=="simfine":return Experiment(self.arch,"sim",self.seed)
        if self.mode in ("pseudo","uncertain"):return Experiment(self.arch,"supervised",self.seed,self.pct,self.draw)
        return None
    def record(self):
        if self.mode not in ALLOWED or self.pct not in BUDGETS:raise ValueError(self)
        if self.mode in PRE+("sim",) and (self.pct!=100 or self.draw!=DRAW):raise ValueError(self)
        prior=self.dep
        parent=validated(prior) if prior else None
        return dict(**asdict(self),id=self.id,lr=self.lr,epochs=32,batch=4,steps=34,deterministic=True,cublas=os.environ["CUBLAS_WORKSPACE_CONFIG"],
            mask_only=self.mode in PRE,init="COCO" if self.mode.startswith("coco") else
            prior.id if prior and self.mode not in ("pseudo","uncertain") else "random",
            parent=prior.id if prior else None,prior_hash=parent["sha256"] if parent else COCO_HASH if self.mode.startswith("coco") else None,
            labels=0 if self.mode in PRE+("sim",) else len(pools.real_ids(self.pct,self.draw)),
            support=(314 if self.mode in PRE else len(pools.unlabeled(self.pct,self.draw)[1]) if self.mode in SEMI else 0),
            inputs=training_signature())


@lru_cache(2)
def devdata():
    return np.load(DATA/"tune.npy",allow_pickle=False)


def validated(t,limit=32):
    row=get(t.path/"run.json")
    assert row["epoch"]>=limit and row["cfg"]["seed"]==t.seed and row["cfg"]["arch"]==t.arch
    if not t.source:assert row["cfg"]["inputs"]==training_signature()
    if sha(t.path/"model.pt")!=row["sha256"]:raise ValueError("Different weights "+t.id)
    return row


def teacher_cache(t,base,names,smoke=False):
    parent=t.dep
    folder=(ARCH/RANK[t.arch]["ids"][0]) if smoke else parent.path
    row=get(folder/"run.json") if smoke else validated(parent)
    root=D/("smoke-pseudo" if smoke else "pseudo")
    root.mkdir(exist_ok=True,parents=True)
    spec=dict(role="teacher-predictions-only",input_names=names,source=folder.name,weights=row["sha256"],
              fingerprint=digest(base.tobytes()),version=training_signature())
    stamp=digest(json.dumps(spec,sort_keys=True).encode("utf8"))[:12]
    p=root/(parent.id+"-"+stamp+".npz")
    meta=p.with_suffix(".json")
    if not p.exists() or not meta.exists():
        m,_=load_model(folder,"cuda",builder=build35)
        values=[]
        for i in range(4):
            y=transform(base,i)
            out=np.concatenate([batches(m,np.ascontiguousarray(y[j:j+4])) for j in range(0,len(y),4)])
            values.append(invert(out,i))
        bat=np.stack(values)
        write_npz(p,simple=bat[0],mean=bat.mean(0),sd=bat.std(0))
        put(meta,dict(spec=spec,sha=sha(p)))
        del m,values,bat
        gc.collect()
        torch.cuda.empty_cache()
    expected=get(meta)
    if expected["spec"]!=spec or sha(p)!=expected["sha"]:raise ValueError("Pseudo source changed")
    with np.load(p,allow_pickle=False) as z:
        return z["simple" if t.mode=="pseudo" else "mean"],z["sd"]


def plan(t,base,prob,sd,ep):
    weak,strong,idx=pools.pairs(base,t.seed,ep)
    if prob is None:return weak,strong,None,None
    # Regenerate matching rotations for static teacher output rather than rotate input alone.
    rng=np.random.default_rng([t.seed,ep,387])
    assert np.array_equal(pools.draw_ids(len(base),len(idx),rng),idx)
    labels=prob[idx]
    std=sd[idx]
    for j,k in enumerate(idx):
        flip=int(rng.integers(4))+(4 if rng.random()<.5 else 0)
        labels[j]=transform(labels[j],flip).copy()
        std[j]=transform(std[j],flip).copy()
        if j<4:np.testing.assert_array_equal(weak[j,0],transform(base[k],flip).astype("f")/255.)
    return weak,strong,labels,std


def create(t):
    gc.collect()
    torch.cuda.empty_cache()
    torch.cuda.reset_peak_memory_stats()
    settings(t.seed)
    m=build35(t.arch)
    moved=0
    if t.mode in ("coco","coco-mask"):
        public_init(m)
        moved=sum(n.numel() for n in m.body.parameters())
    if t.mode in ("ssl","sslteacher","cocossl","simfine"):
        state=reload(t.dep.path/"model.pt")
        moved=transfer(m,t.arch,state["model"],only_encoder=t.mode!="simfine")
        del state
    m=m.cuda().to(memory_format=torch.channels_last)
    teacher=None
    if t.mode in ("teacher","sslteacher"):
        teacher=copy.deepcopy(m).eval().requires_grad_(False)
    opt=torch.optim.AdamW(m.parameters(),lr=t.lr,weight_decay=.005,foreach=False)
    sched=torch.optim.lr_scheduler.CosineAnnealingLR(opt,T_max=32,eta_min=.06*t.lr)
    return m,teacher,opt,sched,moved


class Job:
    def __init__(self,t,smoke=False):
        self.t=t
        self.base=self.prob=self.sd=None
        if t.mode in SEMI+PRE:
            self.base,names=pools.unlabeled(t.pct,t.draw,t.mode in PRE)
            if t.mode in ("pseudo","uncertain"):
                self.prob,self.sd=teacher_cache(t,self.base,names,smoke)
        self.m,self.teacher,self.opt,self.sched,self.moved=create(t)
        self.taps=Taps(self.m,t.arch,t.mode)
        self.step=0
    def close(self):
        self.taps.close()
        self.base=self.prob=self.sd=self.m=self.opt=self.sched=self.teacher=None
    def epoch(self,ep,steps=None):
        t=self.t
        m=self.m
        m.train()
        if t.mode in PRE:
            arr=pools.masked_data(self.base,t.seed,ep)
        else:
            arr=pools.epoch_data(t.mode,t.seed,ep,t.pct,t.draw)
        use_aux=t.mode in SEMI and ep>4
        if use_aux:
            clean,noisy,labels,std=plan(t,self.base,self.prob,self.sd,ep)
        losses=[]
        for j,batch in enumerate(torch.from_numpy(arr).split(4)):
            if steps is not None and j>=steps:break
            b=batch.cuda()
            self.opt.zero_grad(set_to_none=True)
            self.taps.values.clear()
            if t.mode in PRE:
                source=normalize(b[:,:1])
                mask=b[:,1:2]
                x=source*(1-mask)+.5*mask
            else:
                x=normalize(b[:,:1])
            with torch.autocast("cuda",dtype=torch.bfloat16):
                p=m(x)
            if t.mode in PRE:
                supervised_term=reconstruction(p,source,mask)
            else:
                supervised_term=objective(p,b,t.mode,self.taps.values)
            aux,info=torch.zeros((),device="cuda"),torch.zeros(2,device="cuda")
            if t.mode=="align":aux=alignment(self.taps.values[0])
            if use_aux:
                sl=slice(j*2,(j+1)*2)
                uncertainty=None
                if labels is None:
                    z=self.teacher if self.teacher is not None else m
                    z.eval()
                    with torch.no_grad(),torch.autocast("cuda",dtype=torch.bfloat16):
                        target=z(normalize(torch.from_numpy(clean[sl]).cuda())).detach()
                    m.train()
                else:
                    target=torch.from_numpy(labels[sl]).cuda()
                    uncertainty=torch.from_numpy(std[sl]).cuda()
                with torch.autocast("cuda",dtype=torch.bfloat16):
                    q=m(normalize(torch.from_numpy(noisy[sl]).cuda()))
                term,info=semiloss(q,target,t.mode,uncertainty)
                factor=.20 if labels is not None else .65
                aux=term*(min(1.,(ep-4)/8)*factor)
            loss=supervised_term+aux
            update(loss,m,self.opt)
            self.step+=1
            if self.teacher is not None:ema(self.teacher,m,self.step)
            losses.append(torch.cat([torch.stack([loss.detach(),supervised_term.detach(),aux.detach()]),info.detach()]))
        self.sched.step()
        mean=torch.stack(losses).mean(0).cpu().numpy()
        if not np.isfinite(mean).all():raise ValueError("Non-finite objective")
        return dict(zip(["loss","supervised_or_mask","aux","positive_fraction","low_fraction"],map(float,mean)))
    @torch.inference_mode()
    def assess(self):
        if self.t.mode in PRE:
            # Fixed masks on train-only images for a progress check. Never tune to this diagnostic.
            v=pools.masked_data(self.base,self.t.seed,9999)[:12]
            vals=[]
            self.m.eval()
            for g in torch.from_numpy(v).split(4):
                original=normalize(g[:,:1].cuda())
                mask=g[:,1:2].cuda()
                x=original*(1-mask)+.5*mask
                p=self.m(x)
                vals.append(((p-original).abs()*mask).sum()/mask.sum())
            return [dict(cut=None,mask_train_mae=float(torch.stack(vals).mean().item()))]
        self.taps.values.clear()
        result=validate(self.m,devdata(),pools.INDEX["tune"])
        self.taps.values.clear()
        return result


def train(t,limit=32):
    if t.source:return validated(t)
    spec=t.record()
    target=t.path
    target.mkdir(exist_ok=True,parents=True)
    path=target/"run.json"
    if path.is_file():
        row=get(path)
        if row["cfg"]!=spec:raise ValueError("Stale experiment "+t.id)
        if row["epoch"]>=limit:return validated(t,limit)
    t0=perf_counter()
    print(now(),t.id,"to",limit,flush=True)
    log(LEDGER,dict(id=t.id,at=now(),event="start",limit=limit))
    job=Job(t)
    snap=target/"resume.pt"
    m=job.m
    try:
        if snap.exists():
            row,teacher=resume(snap,m,job.opt,job.sched,spec)
            job.step=row["epoch"]*34
            if job.teacher is not None:job.teacher.load_state_dict(teacher,strict=True)
            del teacher
            log(LEDGER,dict(id=t.id,at=now(),event="resume",epoch=row["epoch"]))
        else:
            row=dict(started=now(),cfg=spec,history=[],loss=[],epoch=0,train_seconds=0.,validation_seconds=0.,
                     max_mib=0.,max_reserved_mib=0.,params=sum(x.numel() for x in m.parameters()),
                     transferred=job.moved)
        for ep in range(row["epoch"]+1,limit+1):
            now0=perf_counter()
            loss=job.epoch(ep)
            row["train_seconds"]+=perf_counter()-now0
            row["loss"].append(loss)
            row["epoch"]=ep
            if ep%8==0:
                now0=perf_counter()
                valid=job.assess()
                row["validation_seconds"]+=perf_counter()-now0
                row["history"].append(dict(epoch=ep,options=valid))
                row.update(dev=valid[0],max_mib=max(row["max_mib"],torch.cuda.max_memory_allocated()/2**20),
                           max_reserved_mib=max(row["max_reserved_mib"],torch.cuda.max_memory_reserved()/2**20))
                print(t.id,"epoch",ep,"loss",round(loss["loss"],4),"dev",
                      [round(v,5) for k,v in valid[0].items() if k in ("f1","precision","weak_recall","quality","mask_train_mae")],
                      "time",round(row["train_seconds"],2),flush=True)
                log(LEDGER,dict(id=t.id,at=now(),event="validation",epoch=ep,dev=valid[0]))
                if ep<32 and (ep==limit or ep==16 or t.arch not in ("ds","r50")):
                    teacher=job.teacher.state_dict() if job.teacher is not None else None
                    save_snapshot(snap,m,job.opt,job.sched,row,teacher)
                    log(LEDGER,dict(id=t.id,at=now(),event="checkpoint",epoch=ep))
        p=target/"model.pt"
        atomic_save(dict(model=m.state_dict(),arch=t.arch,cut=row["dev"]["cut"],seed=t.seed,epoch=limit,mode=t.mode),p)
        row.update(ended=now(),status="complete" if limit==32 else "screen",sha256=sha(p),
                   model_bytes=p.stat().st_size,process_peak_mib=process_memory(),last_pass_s=perf_counter()-t0)
        put(path,row)
        if limit==8:put(target/"screen.json",row)
        log(LEDGER,dict(id=t.id,at=now(),event=row["status"],epoch=limit,sha=row["sha256"]))
    finally:
        job.close()
    return row


def safe_train(t,limit=32):
    try:
        r=train(t,limit)
        gc.collect()
        torch.cuda.empty_cache()
        return r
    except Exception:
        log(LEDGER,dict(id=t.id,event="failed",at=now(),trace=traceback.format_exc()[-1800:]))
        raise
