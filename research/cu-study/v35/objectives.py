"""Single changes to the common loss. Synthetic auxiliaries never modify label files."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from common import *
from learn import supervised,torch,F
import numpy as np

SINGLE=("bce","dice","focal","tversky","weak","hard","unweighted","ohem","distance","cldice")
MIXED=("mixed","lowmix","randomize","align","style","stylemix")
SEMI=("teacher","consistency","pseudo","uncertain","sslteacher")
PRE=("mask","coco-mask")
SUPERVISED=("supervised","ssl","coco","cocossl","sim","simfine")
ALLOWED=SINGLE+MIXED+SEMI+PRE+SUPERVISED+("deep",)


def soft_skeleton(t,steps=3):
    def erode(x):
        return torch.minimum(-F.max_pool2d(-x,(1,3),1,(0,1)),-F.max_pool2d(-x,(3,1),1,(1,0)))
    sk=torch.zeros_like(t)
    for i in range(steps):
        smaller=erode(t)
        delta=F.relu(t-F.max_pool2d(smaller,3,1,1))
        sk=sk+delta*(1-sk)
        t=smaller
    return sk


def objective(p,batch,mode,heads=()):
    p=p.float().clamp(1e-6,1-1e-6)
    _,edge,v,weak,soft=batch.split(1,1)[:5]
    if mode=="deep":
        assert len(heads)==3
        q=[F.interpolate(x.float(),size=p.shape[-2:],mode="bilinear",align_corners=False).sigmoid() for x in heads]
        return sum(f*supervised(t,batch) for f,t in zip((.25,.5,1.),q,strict=True))/1.75
    if mode in ("unweighted","ohem"):
        w=1 if mode=="unweighted" else 2
        score=(-w*soft*p.log()-(1-soft)*torch.log1p(-p))*v
        hit=(soft*p*v).sum()
        dice=1-(2*hit+1)/(((p+soft)*v).sum()+1)
        b=score.sum()/v.sum().clamp_min(1)
        if mode=="ohem":
            hard=score.flatten(1).topk(score[0].numel()//4,dim=1,sorted=False).values
            b=.5*b+.5*hard.mean()
        return b+.65*dice
    base=supervised(p,batch,mode if mode in SINGLE else "default")
    if mode=="distance":
        # Distance penalty saturates at four pixels. Absent edges give maximum background distance.
        d=(torch.sqrt((-2*torch.log(soft.clamp_min(1.e-8))).clamp_min(0))*1.18).clamp_max(4)/4
        return base+.35*((p*d+soft*(1-p)*(1-d))*v).sum()/v.sum().clamp_min(1)
    if mode=="cldice":
        sk=soft_skeleton(p)*v
        prec=((sk*soft).sum()+1)/(sk.sum()+1)
        rec=((p*edge*v).sum()+1)/((edge*v).sum()+1)
        return base+.25*(1-2*prec*rec/(prec+rec))
    return base


def alignment(feat):
    x=feat.float()
    n,c=x.shape[:2]
    assert n==4
    x=x.permute(1,0,2,3).reshape(c,n,-1)
    x=x[:min(c,96)]
    x=x/(x.square().mean((1,2),keepdim=True).detach()+1e-3).sqrt()
    def moments(x):
        y=x.flatten(1)
        mu=y.mean(1,keepdim=True)
        q=y-mu
        return mu,q@q.T/(q.shape[1]-1)
    a,A=moments(x[:,:2])
    b,B=moments(x[:,2:])
    return .08*((a-b).square().mean()+(A-B).square().mean())


def reconstruction(p,original,mask):
    error=F.smooth_l1_loss(p.float(),original,reduction="none",beta=.1)
    return (error*mask).sum()/mask.sum().clamp_min(1)


@torch.no_grad()
def ema(teacher,student,step):
    a=min(.99,1-1/(step+1))
    torch._foreach_lerp_(list(teacher.parameters()),list(student.parameters()),1-a)
    for t,s in zip(teacher.buffers(),student.buffers(),strict=True):
        if t.is_floating_point():t.lerp_(s,1-a)
        else:t.copy_(s)


def semiloss(q,t,mode,sd=None):
    p=q.float().clamp(1.e-6,1-1.e-6)
    t=t.detach().float()
    if mode in ("pseudo","uncertain"):
        positive=t>=.72
        negative=(t<=.055)&(F.max_pool2d(t,7,1,3)<.17)
        if mode=="uncertain":
            assert sd is not None
            positive=positive&(sd<=.075)
            negative=negative&(sd<=.025)
        z=-.65*(p.log()*positive).sum()/positive.sum().clamp_min(1)
        z=z-.35*(torch.log1p(-p)*negative).sum()/negative.sum().clamp_min(1)
        return z,torch.stack([positive.float().mean(),negative.float().mean()])
    # Temper negatives to avoid treating faint true edges as certain background.
    prob=(t>.25).float()
    weight=.2+.8*F.max_pool2d(t,5,1,2)
    consistency=((p-t).square()*weight).sum()/weight.sum().clamp_min(1.)
    return 3*consistency,torch.stack([prob.mean(),(t<.055).float().mean()])


class Taps:
    def __init__(self,model,arch,mode):
        self.values=[]
        self.hooks=[]
        if mode=="deep":
            layers=[model.sideout3,model.sideout2,model.final_conv]
        elif mode=="align":
            from v35.encoders import feature_layer
            layers=[feature_layer(model,arch)]
        else:layers=[]
        for layer in layers:
            self.hooks.append(layer.register_forward_hook(self.add))
    def add(self,module,inputs,value):
        self.values.append(value)
    def close(self):
        for h in self.hooks:h.remove()
        self.hooks.clear()
        self.values.clear()
