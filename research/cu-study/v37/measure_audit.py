"""Rebuild key CSV measures directly from saved labels without the training or scoring libraries."""
from pathlib import Path
import csv,math,sys,os
from collections import Counter,defaultdict
from functools import lru_cache
os.environ["CUDA_VISIBLE_DEVICES"]="-1"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37.registry import D,FIRST,SETS,SEEDS,locked
from common import OUT,OLD,read,signature,put,now,get
import cv2
import numpy as np

SYN=D/"synthetic"
CSV=OUT/"reports/0.4.37-synthetic-fields.csv"
MATRIX=cv2.getStructuringElement(cv2.MORPH_CROSS,(3,3))
MASKS={r:np.array([[int(x*x+y*y<=r*r)for x in range(-r,r+1)]for y in range(-r,r+1)],"u1")for r in (1,2)}


def contour(a,valid):
    e=np.zeros(a.shape,bool)
    e[:-1,:]|=(a[:-1,:]!=a[1:,:])&(a[1:,:]>0)
    e[:,:-1]|=(a[:,:-1]!=a[:,1:])&(a[:,1:]>0)
    return np.asarray(e&(a>0)&valid,dtype="u1")


def measure_points(edges,target,r):
    n=cv2.countNonZero(edges)
    if not n:return float(cv2.countNonZero(target)==0)
    cover=cv2.dilate(target,MASKS[r],borderType=cv2.BORDER_CONSTANT,borderValue=0)
    return cv2.countNonZero(cv2.bitwise_and(edges,cover))/n


def areas(ids):
    # Bound allocation even for sparse externally stored region numbers.
    assert ids.dtype.kind in "iu"and ids.min()>=0
    if ids.max()>2*ids.size:
        positive=ids>0
        z=np.zeros(ids.shape,np.int64)
        z[positive]=1+np.unique(ids[positive],return_inverse=True)[1]
    else:z=ids.astype(np.int64)
    counts=np.bincount(z)
    counts[0]=0
    return z,counts


def match_ids(t,nt,p,npred):
    # At IoU >= 1/2, a vertex with two eligible neighbours must occupy precisely
    # their disjoint union. Both neighbours are leaves. Every connected component
    # is a single edge or a two-edge star, so ordered greedy matching is maximal.
    pairs=t*len(npred)+p
    if pairs.max()<1_000_000:
        vector=np.bincount(pairs)
        occupied=np.flatnonzero(vector)
        overlap=vector[occupied]
    else:occupied,overlap=np.unique(pairs,return_counts=True)
    a,b=np.divmod(occupied,len(npred))
    ok=(a!=0)&(b!=0)&(3*overlap>=nt[a]+npred[b])
    used=np.zeros(len(nt),bool)
    taken=np.zeros(len(npred),bool)
    left,right=a[ok],b[ok]
    lc,rc=np.bincount(left),np.bincount(right)
    assert np.all(lc[left]+rc[right]<=3)
    for i,j in zip(left,right,strict=True):
        if not(used[i]or taken[j]):used[i]=taken[j]=True
    return used


@lru_cache(maxsize=2)
def reference(suite,key):
    folder=(D/"fresh"if suite=="fresh"else OLD/suite)/key
    # Binary, little-endian labels and the original geometric evaluation mask.
    def gray(k):
        v=cv2.imdecode(np.fromfile(folder/(k+".pgm"),"u1"),cv2.IMREAD_GRAYSCALE)
        assert v is not None
        return v
    roi=gray("roi")
    raw=np.fromfile(folder/"labels.u32","<u4").reshape(roi.shape)
    assert np.array_equal(raw>0,roi>0)
    inside=cv2.erode(roi,MATRIX,iterations=2,borderType=cv2.BORDER_CONSTANT,borderValue=0)
    mask=(inside!=0)&(gray("uncertain")==0)
    m=get(folder/"sample.json")
    area=m["px_w_nm"]*m["px_h_nm"]
    t,n=areas(raw[mask])
    return t,n,mask,contour(raw,mask),area


def read_labels(suite,key,method):
    where=SYN/suite
    name="labels"
    if method in ("r3","cu31","cu32","cu33"):
        where=(where if suite=="fresh"else OLD/suite)/method
    elif method=="v36":where/= "anchor"
    elif method in ("E-refit","T-refit"):where=where/"adapted"/method[0]
    else:
        tag,name=method.split("-")
        seed=FIRST
        if name in ("second","third"):
            assert tag=="T"
            seed=SEEDS[1 if name=="second"else 2]
            name="protect"
        where=where/"arms"/f"links-{tag}-s{seed}"
    with np.load(where/(key+".npz"),allow_pickle=False) as z:return z[name]


def rebuild(suite,key,method,cut):
    t,n,valid,target,area=reference(suite,key)
    y=read_labels(suite,key,method)
    assert y.shape==valid.shape and area>0
    p,a=areas(y[valid])
    hits=match_ids(t,n,p,a)
    m=int(hits.sum())
    d=np.sqrt(n*(4*area/math.pi))
    tiny=(n>0)&(d<cut)
    nt,npred=np.count_nonzero(n),np.count_nonzero(a)
    d50=float(np.median(d[n>0]))
    med=float(np.median(np.sqrt(a[a>0]*(4*area/math.pi))))if npred else None
    out=dict(predicted_count=npred,reviewed_count=nt,matches=m,valid_px=int(valid.sum()),
        instance_f1_50=2*m/(nt+npred),tiny_n=int(tiny.sum()),tiny_tp=int((tiny&hits).sum()),
        size_error=abs(med-d50)/d50 if med is not None else None,count_error=abs(npred-nt)/nt,
        reviewed_median_ecd_nm=d50,predicted_median_ecd_nm=med)
    boundary=contour(y,valid)
    for r,k in [(1,"final_f1_1px"),(2,"final_f1")]:
        precision=measure_points(boundary,target,r)
        recall=measure_points(target,boundary,r)
        out[k]=2*precision*recall/(precision+recall)if precision+recall else 0.
    out.update(boundary_precision_2px=precision,boundary_recall_2px=recall)
    return out


def verify_row(row,cut):
    key=[row[j]for j in ("suite","id","method")]
    rebuilt=rebuild(*key,cut)
    for column,value in rebuilt.items():
        tab=row[column]
        if value is None:assert tab in (None,""),(key,column,tab)
        else:assert math.isclose(float(tab),value,rel_tol=0,abs_tol=1.e-10),(key,column,value,tab)
    return len(rebuilt)


def probe():
    cut=get(OUT/"size-limits.json")["limits_nm"][0]
    total=0
    for suite in SETS:
        for k in ("cu33","r3","cu32","cu31"):
            x=get(SYN/suite/"base"/(k+".json"))
            for r in x["rows"][::6]:
                q=dict(suite=suite,id=r["id"],method=k,matches=r["info"]["matches"],valid_px=r["info"]["valid_px"],
                       tiny_n=r["tiny"]["all"]["n"],tiny_tp=r["tiny"]["all"]["hit"],**r["metrics"])
                verify_row(q,cut)
                total+=1
    print("Baseline records",total,flush=True)


def main():
    _,token=locked()
    start=now()
    cut=get(OUT/"size-limits.json")["limits_nm"][0]
    groups=defaultdict(dict)
    with CSV.open(encoding="utf-8-sig",newline="")as f:
        for row in csv.DictReader(f):
            suite,key,method=(row[j]for j in ("suite","id","method"))
            assert suite in SETS and key.startswith("synthetic-")and key[10:].isdigit()
            assert method not in groups[suite,key]
            groups[suite,key][method]=row
    assert len(groups)==324
    methods=set(next(iter(groups.values())))
    assert len(methods)==30
    total=0
    checks=0
    cases=Counter()
    for (suite,key),rows in sorted(groups.items()):
        assert set(rows)==methods
        for row in rows.values():
            checks+=verify_row(row,cut)
            total+=1
            cases[suite]+=1
        if total%810==0:print(total,checks,now(),flush=True)
    assert dict(cases)=={s:3240 for s in SETS} and checks==15*9720
    put(SYN/"audit.json",dict(rows=total,values=checks,groups=dict(cases),started=start,ended=now(),token=token,
        inputs=signature([CSV,Path(__file__).resolve(),SYN/"report.json",OUT/"size-limits.json"])))
    print("Independent synthetic checks",total,checks,flush=True)


if __name__=="__main__":
    cv2.setNumThreads(1)
    if "--probe"in sys.argv:probe()
    else:main()
