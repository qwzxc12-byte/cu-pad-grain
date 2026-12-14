"""Compact comparison models. Uses only installed PyTorch and the project's encoders."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parent))
import common
import torch
from torch import nn
from torch.nn import functional as F

ARCHS=("ds","nested","convnext","segformer","hybrid","plain","attention","resnet")
FAMILY={a:("transformer" if a=="segformer" else "hybrid" if a=="hybrid" else "cnn") for a in ARCHS}


def layer(c,d,k=3,s=1):
    return nn.Sequential(nn.Conv2d(c,d,k,stride=s,padding=k//2,bias=False),
                         nn.GroupNorm(8,d),nn.SiLU())


def block(c,d):
    return nn.Sequential(layer(c,d),layer(d,d))


def resize(t,like):
    return F.interpolate(t,size=like.shape[-2:],mode="bilinear",align_corners=False)


def normalize(gray):
    # Uniform local contrast plane for all compared architectures. Gray in [0,1].
    g=gray.float()
    with torch.autocast(device_type=g.device.type,enabled=False):
        pair=torch.cat([g,g*g],dim=1)
        pair=F.avg_pool2d(pair,(1,15),1,(0,7),count_include_pad=False)
        avg,square=F.avg_pool2d(pair,(15,1),1,(7,0),count_include_pad=False).chunk(2,1)
        sd=((square-avg*avg).clamp_min(0)+(3/255)**2).sqrt()
        return (.5+.2*(g-avg)/sd+.25*(g-.5)).clamp(0,1)


class Mixer(nn.Module):
    """Pre-normalized self attention, optional spatial reduction and a spatial feed-forward block."""
    def __init__(self,c,h,r=1):
        super().__init__()
        self.h=h
        self.norm=nn.LayerNorm(c)
        self.q=nn.Linear(c,c)
        self.kv=nn.Linear(c,c*2)
        self.out=nn.Linear(c,c)
        self.compress=nn.Sequential(nn.Conv2d(c,c,r,r),nn.GroupNorm(1,c)) if r>1 else None
        self.pre=nn.LayerNorm(c)
        self.expand=nn.Linear(c,4*c)
        self.dw=nn.Conv2d(4*c,4*c,3,padding=1,groups=4*c)
        self.contract=nn.Linear(4*c,c)

    def forward(self,x):
        b,c,h,w=x.shape
        tokens=x.flatten(2).transpose(1,2)
        a=self.norm(tokens)
        small=a
        if self.compress is not None:
            small=self.compress(a.transpose(1,2).reshape(b,c,h,w)).flatten(2).transpose(1,2)
        def sh(t):
            return t.reshape(b,-1,self.h,c//self.h).transpose(1,2)
        k,v=self.kv(small).chunk(2,-1)
        att=F.scaled_dot_product_attention(sh(self.q(a)),sh(k),sh(v))
        z=tokens+self.out(att.transpose(1,2).reshape(b,-1,c))
        t=self.expand(self.pre(z)).transpose(1,2).reshape(b,4*c,h,w)
        z=z+self.contract(F.gelu(self.dw(t).flatten(2).transpose(1,2)))
        return z.transpose(1,2).reshape(b,c,h,w)


class Pyramid(nn.Module):
    """SegFormer-style hierarchical backbone. Local variant, not a published weight set."""
    def __init__(self):
        super().__init__()
        cs=(32,64,160,256)
        self.stages=nn.ModuleList()
        self.reduce=nn.ModuleList()
        for i,c in enumerate(cs):
            step=4 if i==0 else 2
            conv=layer(cs[i-1] if i else 1,c,2*step-1,step)
            self.stages.append(nn.Sequential(conv,Mixer(c,c//32,8>>i),Mixer(c,c//32,8>>i)))
            self.reduce.append(nn.Conv2d(c,64,1))
        self.dec=nn.Sequential(layer(256,96,1),nn.Conv2d(96,1,1))

    def forward(self,x):
        maps=[]
        t=x
        for stage,proj in zip(self.stages,self.reduce):
            t=stage(t)
            maps.append(proj(t))
        return resize(self.dec(torch.cat([resize(m,maps[0]) for m in maps],dim=1)),x).sigmoid()


class Gate(nn.Module):
    def __init__(self,c):
        super().__init__()
        self.query=nn.Conv2d(2*c,c,1)
        self.key=nn.Conv2d(c,c,1)
        self.reduce=nn.Conv2d(c,1,1)

    def forward(self,x,context):
        return x*torch.sigmoid(self.reduce(F.silu(self.query(context)+self.key(x))))


class LocalNet(nn.Module):
    """Matched four-level skeleton for the local, attention, nested and hybrid controls."""
    def __init__(self,kind,out=1):
        super().__init__()
        self.kind=kind
        cs=(24,48,96,192)
        self.enc=nn.ModuleList(block(cs[i-1] if i else 1,c) for i,c in enumerate(cs))
        self.mid=nn.Sequential(Mixer(192,6),Mixer(192,6)) if kind=="hybrid" else nn.Identity()
        self.up=nn.ModuleDict()
        if kind=="attention":
            self.gates=nn.ModuleList(Gate(c) for c in cs[:-1])
        for j in range(1,4):
            for i in range(4-j):
                if kind=="nested" or i+j==3:
                    self.up[f"{i}{j}"]=block(cs[i]*(j+2 if kind=="nested" else 3),cs[i])
        self.head=nn.Conv2d(cs[0],out,1)
        if kind=="nested":
            self.aux=nn.ModuleList(nn.Conv2d(cs[0],1,1) for _ in range(2))

    def features(self,x):
        vals={}
        for i,op in enumerate(self.enc):
            x=op(x if not i else F.max_pool2d(x,2))
            vals[i,0]=x
        vals[3,0]=self.mid(vals[3,0])
        for k,op in self.up.items():
            i,j=map(int,k)
            t=resize(vals[i+1,j-1],vals[i,0])
            prior=[vals[i,q] for q in range(j)] if self.kind=="nested" else [vals[i,0]]
            if self.kind=="attention":
                prior=[self.gates[i](prior[0],t)]
            vals[i,j]=op(torch.cat([*prior,t],1))
        return vals

    def forward(self,x):
        f=self.features(x)
        y=self.head(f[0,3]).sigmoid()
        if self.kind=="nested":
            aux=(self.aux[0](f[0,1]).sigmoid()*.25 + self.aux[1](f[0,2]).sigmoid()*.5)
            y=(y+aux)/1.75
        return y


def build(name):
    if name=="ds":
        from grain_zpr19 import GrainBoundaryDS
        return GrainBoundaryDS()
    if name in ("resnet","convnext"):
        from label192.arch192 import EncoderUNet
        return EncoderUNet("resnet34" if name=="resnet" else "convnext_tiny",pretrained=False)
    if name=="segformer":
        return Pyramid()
    if name not in ARCHS:
        raise KeyError(name)
    return LocalNet(name)
