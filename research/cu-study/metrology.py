"""Anisotropic, sparse instance statistics on a fixed reviewed region."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parent))
from common import *
import numpy as np
from scipy import ndimage as ndi
from scipy.stats import wasserstein_distance
from collections import defaultdict
import grain_nn as nn

BANDS=("tiny","small","medium","big","huge")
TUNE=Path("target/verification-0.4.32/expanded")


def scales(meta):
    x,y=map(float,(meta["px_w_nm"],meta["px_h_nm"]))
    if not all(0<p<np.inf for p in [x,y]):raise ValueError("Both physical scales are required")
    return x,y


def thresholds():
    a=[]
    for i in range(740000,740018):
        name=f"synthetic-{i}"
        sx,sy=scales(get(TUNE/name/"sample.json"))
        with np.load(DATA/"sim-tune"/(name+".npz")) as z:
            assert float(z["area"])==sx*sy
            ids,n=np.unique(z["labels"][z["valid"]],return_counts=True)
            assert ids.min()>0
            a.append(2*np.sqrt(n*sx*sy/np.pi))
    t=np.concatenate(a)
    return dict(n=len(t),limits_nm=np.percentile(t,[10,30,70,90],method="linear").tolist(),
                sources=signature([TUNE/f"synthetic-{i}"/"sample.json" for i in range(740000,740018)]+
                                  [DATA/"synth.json",HERE/"METRICS.md",HERE/"metrology.py"]))


def bands(z,bounds):
    a,b,c,d=bounds
    return ((z>=a).astype(np.int8)+(z>=b)+(z>c)+(z>d))


def mean(a):
    return float(np.mean(a)) if np.size(a) else None


def ratio(u,v):
    return float(u/v) if v else None


def relative(p,t):
    return float(abs(p/t-1)) if t and p is not None else None


def indices(t):
    return np.flatnonzero(t)


def partition(o):
    total=float(o.intersection.sum())
    def pairs(x):return float((x.astype("f8")*(x-1)).sum()/2)
    tp=pairs(o.intersection)
    t=pairs(o.truth_area)
    p=pairs(o.pred_area)
    expected=t*p/max(1,total*(total-1)/2)
    norm=.5*(t+p)-expected
    ari=(tp-expected)/norm if norm else 1.
    x=o.intersection
    w=x/total
    merge=float((w*np.log2(o.pred_area[o.pred_index]/x)).sum())
    split=float((w*np.log2(o.truth_area[o.truth_index]/x)).sum())
    return dict(ari=ari,vi_merge=merge,vi_split=split,vi=merge+split)


def ap_values(o,confidence,first,iou):
    # All valid IDs, with confidence determined before examining overlaps.
    pairs=defaultdict(list)
    for k in np.flatnonzero(iou>=.5):
        pairs[int(o.pred_index[k])].append((float(iou[k]),int(o.truth_index[k])))
    order=indices(o.pred_ids>0)
    order=order[np.lexsort((first[order],-confidence[order]))]
    truth=int((o.truth_ids>0).sum())
    thresholds=np.arange(50,100,5)/100
    vals=[]
    for cutoff in thresholds:
        seen=set()
        ok=np.zeros(len(order),int)
        for j,p in enumerate(order):
            if int(p) not in pairs:continue
            for value,k in sorted(pairs[int(p)],key=lambda a:(-a[0],a[1])):
                if k not in seen and value>=cutoff:
                    seen.add(k)
                    ok[j]=1
                    break
        hit=np.cumsum(ok)
        precision=hit/np.arange(1,len(ok)+1)
        envelope=np.maximum.accumulate(np.r_[precision,0][::-1])[::-1]
        bins=np.searchsorted(hit*100,np.arange(101)*truth,side="left")
        vals.append(float(envelope[bins].mean()))
    return dict(ap50=vals[0],ap75=vals[5],ap=float(np.mean(vals)),ap_by_threshold=vals)


def geometry(ids,valid,levels,sx,sy,gray=None):
    # Every valid label is in levels. All computations use compact indices, including for large raw IDs.
    g=np.full(valid.shape,-1,np.int32)
    ii=np.searchsorted(levels,ids[valid])
    g[valid]=ii
    zeros=levels==0
    real=valid&(ids>0)
    g[~real]=-1
    y,x=np.nonzero(valid)
    k=len(levels)
    cnt=np.bincount(ii,minlength=k)
    first=np.full(k,valid.size,np.int64)
    np.minimum.at(first,ii,y*ids.shape[1]+x)
    x=x.astype(float)*sx
    y=y.astype(float)*sy
    def avg(v):
        return np.bincount(ii,weights=v,minlength=k)/cnt
    dx=x-avg(x)[ii]
    dy=y-avg(y)[ii]
    a,b,c=avg(dx*dx)+sx*sx/12,avg(dy*dy)+sy*sy/12,avg(dx*dy)
    radius=np.sqrt((a-b)**2+4*c*c)
    aspect=np.sqrt((a+b+radius)/np.maximum(1e-14,a+b-radius))
    perimeter=np.zeros(k)
    internal_nm=0.
    internal_px=0
    gradient=np.zeros(k)
    neighbors=np.zeros(k)
    cut=np.zeros(k,bool)
    for axis,unit in [(0,sx),(1,sy)]:
        t=np.moveaxis(g,axis,0)
        v=np.moveaxis(valid,axis,0)
        before,after=t[:-1],t[1:]
        diff=before!=after
        shared=diff&(before>=0)&(after>=0)
        count=int(shared.sum())
        internal_nm+=unit*count
        internal_px+=count
        if gray is not None:
            image=np.moveaxis(gray,axis,0)
            contrast=np.abs(image[1:][shared].astype(float)-image[:-1][shared])
            for z in (before,after):
                gradient+=np.bincount(z[shared],weights=contrast,minlength=k)
                neighbors+=np.bincount(z[shared],minlength=k)
        for z,other in [(before,v[1:]),(after,v[:-1])]:
            perimeter+=unit*np.bincount(z[diff&(z>=0)],minlength=k)
            cut[z[(z>=0)&~other]]=True
        for outer in (t[0],t[-1]):
            good=outer[outer>=0]
            perimeter+=unit*np.bincount(good,minlength=k)
            cut[good]=True
    area=cnt*sx*sy
    ecd=2*np.sqrt(area/np.pi)
    circ=4*np.pi*area/np.maximum(perimeter**2,1.e-15)
    circ[zeros]=0.
    keep=~zeros
    return dict(keep=keep,cut=cut,area=area,ecd=ecd,aspect=aspect,circularity=circ,perimeter=perimeter,
                internal_nm=internal_nm,internal_px=internal_px,confidence=gradient/np.maximum(1,neighbors),first=first)


def measures(arr,footprint):
    keep=arr["keep"]
    whole=keep&~arr["cut"]
    ec,area=arr["ecd"][keep],arr["area"][keep]
    q=np.percentile(ec,[10,50,90]).tolist() if len(ec) else [None]*3
    return dict(count=int(keep.sum()),whole_count=int(whole.sum()),cut_count=int((keep&~whole).sum()),
             area_nm2=mean(area),mean_nm=mean(ec),weighted_nm=float(np.average(ec,weights=area)) if len(ec) else None,
             d10_nm=q[0],d50_nm=q[1],d90_nm=q[2],whole_d50_nm=float(np.median(arr["ecd"][whole])) if whole.any() else None,
             aspect=mean(arr["aspect"][keep]),circularity=mean(arr["circularity"][keep]),
             whole_aspect=mean(arr["aspect"][whole]),whole_circularity=mean(arr["circularity"][whole]),
             boundary_nm=float(arr["internal_nm"]),boundary_px=arr["internal_px"],
             area_total_nm2=float(area.sum()),density_um2=float(keep.sum()/(footprint/1.e6)))


def instance_detail(truth,pred,valid,gray,sx,sy,limits,o=None,locate=False):
    if not np.isfinite([sx,sy]).all() or min(sx,sy)<=0:raise ValueError("physical dimensions")
    if valid.dtype!=bool or not valid.any() or not (truth[valid]>0).all():raise ValueError("Complete IDs needed")
    if any(x.shape!=valid.shape for x in (truth,pred,gray)):raise ValueError("Unexpected image size")
    o=nn.grain_overlap(pred,truth,valid) if o is None else o
    ref=geometry(truth,valid,o.truth_ids,sx,sy)
    out=geometry(pred,valid,o.pred_ids,sx,sy,gray)
    t=ref["keep"]
    p=out["keep"]
    n,npr=int(t.sum()),int(p.sum())
    area=float(valid.sum()*sx*sy)
    ta,pa=measures(ref,area),measures(out,area)
    errors={k:relative(pa[k],v) for k,v in ta.items()}
    idx,jdx=o.truth_index,o.pred_index
    union=o.truth_area[idx]+o.pred_area[jdx]-o.intersection
    iou=o.intersection/union
    both=t[idx]&p[jdx]
    iou[~both]=0
    strict=iou>.5
    hit=o.matched>=0
    reverse=np.full(len(p),-1,int)
    reverse[o.matched[hit]]=indices(hit)
    pair=both&(o.matched[idx]==jdx)
    status=int(pair.sum())
    assert int(hit.sum())==status
    best=np.zeros(len(t))
    np.maximum.at(best,idx,iou)
    matched_iou=np.zeros(len(t))
    matched_iou[idx[pair]]=iou[pair]
    tt,pp=nn.significant_parts(o,include_contained=True)
    topology=nn.topology_counts(tt,pp)
    merge_parts=both&(o.intersection>=4)&((10*o.intersection>=o.pred_area[jdx])|(o.intersection==o.truth_area[idx]))
    merged=np.zeros(len(t),bool)
    merged[idx[merge_parts&(pp[jdx]>=2)]]=True
    split=tt>=2
    bins_t,bins_p=bands(ref["ecd"],limits),bands(out["ecd"],limits)
    groups={}
    for j,k in enumerate(BANDS):
        a=t&(bins_t==j)
        b=p&(bins_p==j)
        groups[k]=dict(n=int(a.sum()),npred=int(b.sum()),tp=int((a&hit).sum()),pred_tp=int((b&(reverse>=0)).sum()),
                       missed=int((a&~hit).sum()),split=int((a&split).sum()),in_merge=int((a&merged).sum()),
                       best_iou_sum=float(best[a].sum()),matched_iou_sum=float(matched_iou[a].sum()),
                       extreme_cuts=int((a&ref["cut"]).sum()))
    tiny=t&(bins_t==0)&~hit
    after=ref["ecd"][t&~tiny]
    d10,d50=np.percentile(after,[10,50]).tolist() if len(after) else (None,None)
    missing=dict(n=int(tiny.sum()),d10_shift_nm=d10-ta["d10_nm"] if d10 is not None else None,
                 d50_shift_nm=d50-ta["d50_nm"] if d50 is not None else None)
    same_pred=o.matched[hit]
    individual={}
    for k in ("area","ecd","aspect","circularity"):
        individual[k]=mean(np.abs(out[k][same_pred]/ref[k][hit]-1))
    info=dict(instance_precision=ratio(status,npr),instance_recall=ratio(status,n),
              instance_f1=ratio(2*status,npr+n),matched_iou=mean(iou[pair]),
              best_iou=mean(best[t]),pq=float(iou[strict].sum()*2/(n+npr)),
              valid_px=int(valid.sum()),footprint_nm2=area,scale_nm=[float(sx),float(sy)],
              missing_px=int((valid&(pred==0)).sum()),n=n,predicted=npr,matches=status,**topology,
              **partition(o),**ap_values(o,out["confidence"],out["first"],iou),
              bins=groups,truth=ta,pred=pa,errors=errors,matched_errors=individual,
              wasserstein_nm=float(wasserstein_distance(ref["ecd"][t],out["ecd"][p])) if npr else None,
              omitted_small=missing)
    if not locate:return info
    return info,dict(merged_ids=o.pred_ids[pp>=2],split_ids=o.truth_ids[split],missed_small_ids=o.truth_ids[tiny],
                     missed_ids=o.truth_ids[t&~hit],missed_positive=o.pred_ids[p&(reverse<0)])


def summary(items):
    def valid(vals):
        z=[float(x) for x in vals if x is not None]
        return dict(mean=mean(z),n=len(z),missing=len(items)-len(z))
    keys="instance_precision instance_recall instance_f1 matched_iou best_iou pq ap50 ap75 ap ari vi_merge vi_split vi wasserstein_nm".split()
    result={k:valid([x[k] for x in items]) for k in keys}
    for group in ("truth","pred","errors","matched_errors","omitted_small"):
        result[group]={k:valid([x[group][k] for x in items]) for k in items[0][group]}
    bins={}
    for k in BANDS:
        r={u:sum(x["bins"][k][u] for x in items) for u in items[0]["bins"][k]}
        rec=ratio(r["tp"],r["n"])
        pre=ratio(r["pred_tp"],r["npred"])
        f1=2*rec*pre/(rec+pre) if rec is not None and pre is not None and rec+pre else (
            0 if rec is not None and pre is not None else None)
        bins[k]=dict(**r,recall=rec,precision=pre,f1=f1,best_iou=ratio(r["best_iou_sum"],r["n"]),
                     matched_iou=ratio(r["matched_iou_sum"],r["tp"]),merge_rate=ratio(r["in_merge"],r["n"]),
                     split_rate=ratio(r["split"],r["n"]))
    sums={k:sum(r[k] for r in items) for k in "n predicted matches merged over_split merge_excess split_excess missing_px".split()}
    result.update(bins=bins,total=sums,rates=nn.topology_rates(sums,sums["n"],sums["predicted"]))
    return result


if __name__=="__main__":
    value=thresholds()
    p=OUT/"size-limits.json"
    if p.is_file():assert get(p)==value
    else:put(p,value)
    print(value["n"],value["limits_nm"])
