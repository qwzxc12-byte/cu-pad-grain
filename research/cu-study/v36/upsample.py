"""Deterministic 2x bilinear gradient by a separable sum, avoiding scatter-add atomics."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from common import *
from grain_links import GrainLinks,torch,F


def reduce2(x,ax):
    lo,hi=x.unflatten(ax,(x.size(ax)//2,2)).unbind(ax+1)
    n=lo.size(ax)
    left=torch.cat((lo.narrow(ax,0,1),hi.narrow(ax,0,n-1)),ax)
    right=torch.cat((lo.narrow(ax,1,n-1),hi.narrow(ax,n-1,1)),ax)
    return (lo+hi)*.75+(left+right)*.25


class Twice(torch.autograd.Function):
    @staticmethod
    def forward(ctx,x):
        h,w=x.shape[-2:]
        return torch.ops.aten.upsample_bilinear2d.default(x,[h*2,w*2],False)
    @staticmethod
    def backward(ctx,g):
        v=g.float() if g.dtype in (torch.bfloat16,torch.float16)else g
        return reduce2(reduce2(v,3),2).to(g.dtype)


class LocalLinks(GrainLinks):
    """Use the unmodified inference routine. Training uses the same layers and 2x grid."""
    def forward(self,gray):
        if not self.training or not gray.is_cuda:return super().forward(gray)
        x=(gray-127.5)/32
        padded=F.pad(x,(1,1,1,1),mode="replicate")
        offsets=torch.cat((padded[:,:,1:-1,2:],padded[:,:,2:,1:-1],
                           padded[:,:,1:-1,:-2],padded[:,:,:-2,1:-1]),1)-x
        residual=x-F.avg_pool2d(x,7,1,3,count_include_pad=False)
        a=self.first(torch.cat((x,residual,offsets,offsets.abs()),1))
        b=self.second(F.max_pool2d(a,2))
        c=self.third(F.max_pool2d(b,2))
        d=self.fourth(F.max_pool2d(c,2))
        d=d+self.mid(d)
        def up(op,t,prior):
            return op(torch.cat((Twice.apply(t),prior),dim=1))
        return self.final(up(self.up1,up(self.up2,up(self.up3,d,c),b),a))
