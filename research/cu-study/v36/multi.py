"""13 scalar outputs on the existing links backbone. No test or deployment code."""
from pathlib import Path
import sys,os
os.environ["CUBLAS_WORKSPACE_CONFIG"]=":4096:8"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v36.targets import *
from learn import settings,process_memory,reload,environment,torch,perf_counter,F,cv2
from grain_links import GrainLinks,LinkAverage,link_loss,_align_flips
import torch.nn as nn

PARENTS=("linksB","linksB2","linksB3")
OUTCH=13
BATCH=4
HEADS=dict(A=[8],B=[8,9],C=[8,10],D=[*range(9)],E=[*range(9),10],G=[*range(9),10,11],
           W=[*range(9),10,11],T=[*range(9),10,11,12])


def configure(seed):
    settings(seed)
    torch.use_deterministic_algorithms(True)


def parent(seed):
    tag=PARENTS[SEEDS.index(seed)]
    winner=get(S33/tag/"selection.json")["winner"]
    p=S33/tag/f"links-{winner}.pt"
    h=sha(p)
    assert read(S33/"synth"/tag/"head.sha").strip()==h
    assert get(OUT/"history/contacts"/(tag+".json"))["inputs"][p.as_posix()]==h
    return p,h


def build(engine=GrainLinks):
    net=engine()
    prev=net.final[-1]
    assert prev.in_channels==32 and prev.out_channels==8
    net.final[-1]=nn.Conv2d(32,OUTCH,1)
    # Preserve the exact initialization of the legacy links.
    with torch.no_grad():
        net.final[-1].weight[:8].copy_(prev.weight)
        net.final[-1].bias[:8].copy_(prev.bias)
    return net


def initialize(arch,seed,engine=GrainLinks):
    if arch not in TAGS:raise ValueError("Unknown condition")
    configure(seed)
    model=build(engine)
    if arch in WARM:
        path,h=parent(seed)
        z=reload(path)
        weights=z["links"]
        target=model.state_dict()
        assert target.keys()==weights.keys()
        with torch.no_grad():
            for k,v in weights.items():
                if k in ("final.2.weight","final.2.bias"):target[k][:8].copy_(v)
                else:target[k].copy_(v)
        model.load_state_dict(target,strict=True)
    return model


def objective(z,x,tag):
    g,v,b,i,d,q,w,t,low,high,iv,dv=x.split(1,dim=1)
    y=z.float()
    p=torch.sigmoid(y[:,8:9])
    av=lambda x,v:(x*v).sum()/v.sum().clamp_min(1.)
    def bce(b,prob,weight=1.):
        return F.binary_cross_entropy_with_logits(prob,b,reduction="none")*(1+(weight-1)*b)
    dice=1-(2*(v*b*p).sum()+1)/((v*(b+p)).sum()+1)
    main=av(bce(b,y[:,8:9],2.),v)+.65*dice
    extra={}
    if tag=="B":extra["interior"]=.35*av(bce(i,y[:,9:10]),iv)
    if tag in ("C","E","G","W","T"):
        dist=F.smooth_l1_loss(y[:,10:11].sigmoid(),d/255.,reduction="none",beta=.10)
        extra["distance"]=.6*av(dist,dv)
    if tag in LINK:
        # All labels are regenerated after the flips. True contact loss is unchanged.
        extra["links"]=2*link_loss(lambda _:y[:,:8],g,low+high*256.,v,(q/255).square(),w)
    if tag in ("G","W","T"):
        target=(p.detach()-b).abs()
        extra["uncertainty"]=.25*av(bce(target,y[:,11:12]),v)
    if tag=="T":extra["tiny"]=.35*av(bce(t,y[:,12:13],12.),v)
    return main+sum(extra.values()),dict(boundary=main,**extra)


class Fit:
    def __init__(self,tag,seed,lr,epochs,engine=GrainLinks):
        self.net=initialize(tag,seed,engine).to("cuda",memory_format=torch.channels_last).train()
        self.tag,self.seed=tag,seed
        self.ema=LinkAverage(self.net)
        self.optim=torch.optim.AdamW(self.net.parameters(),lr=lr,weight_decay=.005,foreach=False)
        self.sched=torch.optim.lr_scheduler.CosineAnnealingLR(self.optim,T_max=epochs,eta_min=lr*.08)

    def epoch(self,arr,ep,limit=0,offset=0):
        rng=np.random.default_rng([self.seed,ep,3600])
        order=rng.permutation(len(arr))
        flip=1-2*rng.integers(0,2,size=(len(arr),2))
        losses=[]
        self.net.train()
        for j in range(offset*BATCH,len(order),BATCH):
            if limit and len(losses)>=limit:break
            batch=np.stack([arr[order[k],:,::flip[k,0],::flip[k,1]]for k in range(j,j+BATCH)])
            data=torch.from_numpy(batch).to("cuda",dtype=torch.float32,memory_format=torch.channels_last)
            self.optim.zero_grad(set_to_none=True)
            with torch.autocast("cuda",dtype=torch.bfloat16):
                z=self.net(data[:,:1])
            loss,parts=objective(z,data,self.tag)
            loss.backward()
            torch.nn.utils.clip_grad_norm_(self.net.parameters(),max_norm=5.,error_if_nonfinite=True)
            self.optim.step()
            self.ema.add(self.net)
            losses.append(torch.stack([loss.detach(),*(t.detach() for t in parts.values())]))
        self.sched.step()
        v=torch.stack(losses).mean(0).cpu().numpy()
        if not np.isfinite(v).all():raise ValueError("Non-finite training loss")
        return dict(zip(["loss",*parts],map(float,v)))

    def extra(self):
        return dict(ema=self.ema.model.state_dict(),updates=self.ema.updates)

    def recover(self,extra):
        self.ema.model.load_state_dict(extra["ema"])
        self.ema.updates=extra["updates"]


@torch.inference_mode()
def probability(m,raw,flips=True):
    if raw.dtype!=np.uint8 or raw.ndim!=2:raise ValueError("8-bit single channel required")
    h,w=raw.shape
    device=next(m.parameters()).device
    out=np.zeros((OUTCH,h,w),"f")
    m.eval()
    views=((1,1),(1,-1),(-1,1),(-1,-1)) if flips else ((1,1),)
    for dy,dx in views:
        x=np.pad(raw[::dy,::dx],((0,-h%8),(0,-w%8)),mode="edge").copy()
        t=torch.from_numpy(x).to(device,dtype=torch.float32)[None,None]
        p=m(t).sigmoid()[0,:,:h,:w].cpu().numpy()
        out[:8]+=_align_flips(p[:8],dy,dx)/len(views)
        out[8:]+=p[8:,::dy,::dx]/len(views)
    if not np.isfinite(out).all()or out.min()<0 or out.max()>1:raise ValueError("Invalid probabilities")
    return out


def decode_model(folder,device="cuda"):
    meta=get(folder/"run.json")
    assert meta["sha256"]==sha(folder/"model.pt")
    obj=reload(folder/"model.pt")
    assert obj["cfg"]==meta["cfg"] and obj["epoch"]==meta["epoch"]
    configure(meta["cfg"]["seed"])
    m=build()
    m.load_state_dict(obj["model"],strict=True)
    return m.to(device).eval()
