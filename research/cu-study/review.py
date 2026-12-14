"""Check candidate inliers against reviewed areas, record support exclusions and nested budgets."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parent))
from audit import *
from functools import lru_cache

OVERLAY=[37,42,43,44,46,53,54,56,57,58,59,66,67,77,85,91,115,116,183,195,208]
OTHER=[*range(16,22),*range(60,65),68,*range(69,75),81,82,83,84,86,88,92,117]
USE=[i for i in range(226) if i not in OVERLAY+OTHER]


def support():
    base=get(DATA/"index.json")
    unl=base["unlabeled"]
    raw=np.load(DATA/"unlabeled.npy",allow_pickle=False)
    train=np.load(DATA/"train.npy",allow_pickle=False)
    assert len(unl)==len(raw)==226 and not set(OVERLAY)&set(OTHER)
    totals={}
    for role,values in base.items():
        for r in values:
            k="train" if role=="unlabeled" else role
            assert totals.setdefault(r["doi"],k)==k
    for i in USE:
        q=unl[i]
        assert q["pixels"]==digest(raw[i].tobytes())
        x,y,w,h=q["xywh"]
        for r in base["train"]+[unl[j] for j in USE if j<i]:
            if q["key"]!=r["key"]:continue
            a,b,c,d=r["xywh"]
            gap=8 if r in base["train"] else 0
            assert a+c+gap<=x or b+d+gap<=y or x+w+gap<=a or y+h+gap<=b
    with zipfile.ZipFile("dist/Cu-grain-real-boundaries-0.4.33.zip") as archive:
        factors={t["name"]:int(t["factor"]) for t in json.loads(archive.read("dataset/manifest.json"))["training_tiles"]}
    info={}
    for role in ["train","tune"]:
        a=np.load(DATA/(role+".npy"),allow_pickle=False)
        for i,r in enumerate(base[role]):
            q=factors.get(r["tile"],1)
            w,h=[n//q for n in r["xywh"][2:]]
            assert digest(a[i,0,:h,:w].tobytes())==r["pixels"]
        im,e,v,w=a.transpose(1,0,2,3)
        assert ((w<=e)&(e<=v)&(v<=1)).all() and v.any((1,2)).all()
        info[role]=dict(valid=int(v.sum()),boundary=int(e.sum()),weak=int(w.sum()),
                        valid_fraction=float(v.mean()),blank=np.flatnonzero(~e.any((1,2))).tolist(),
                        low_contrast=np.flatnonzero(im.std((1,2))<7).tolist())
    budgets={}
    # Equal paper sets at a given fraction across models, random order independent of predictions.
    sizes=Counter(x["doi"] for x in base["train"])
    for draw in range(5):
        rng=np.random.default_rng(86420+draw)
        papers=np.array(sorted(sizes))
        counts=np.array([sizes[p] for p in papers])
        for trial in range(200):
            order=rng.random((5000,len(papers))).argsort(axis=1)
            cum=counts[order].cumsum(axis=1)
            good=np.flatnonzero(np.logical_and.reduce([(cum==v).any(1) for v in (14,34,68,102)]))
            if good.size:
                idx=order[good[0]]
                break
        else:
            raise ValueError("No valid nested draws")
        parts={}
        for pct,n in zip([10,25,50,75,100],[14,34,68,102,136]):
            used=set(papers[idx[counts[idx].cumsum()<=n]].tolist())
            ids=[i for i,r in enumerate(base["train"]) if r["doi"] in used]
            assert len(ids)==n
            assert not used&{r["doi"] for i,r in enumerate(base["train"]) if i not in ids}
            parts[str(pct)]=dict(indices=ids,papers=sorted(used),fields=len({base["train"][i]["key"] for i in ids}),
                                 valid=int(train[ids,2].sum()),edge=int(train[ids,1].sum()),weak=int(train[ids,3].sum()))
        budgets[str(draw)]=parts
    used=[unl[i] for i in USE]
    return dict(overlay=OVERLAY,other=OTHER,accepted=USE,fields=len({x["key"] for x in used}),
                papers=len({x["doi"] for x in used}),quality=info,budgets=budgets,factors=factors)


def inspect_matches():
    sys.path.insert(0,str(S32.resolve()))
    from geometric_review import fields,features,align,read_masks
    cv2.setNumThreads(1)
    cv2.ocl.setUseOpenCL(False)
    meta,images=fields()
    _,valid=read_masks(images)
    new,imgs,_=local_panels()
    images.update(imgs)
    valid.update({k:np.ones_like(v,bool) for k,v in imgs.items()})
    @lru_cache(None)
    def lookup(k,flip):
        return features(np.fliplr(images[k]) if flip else images[k])
    support={k:np.zeros_like(v,bool) for k,v in images.items()}
    unl=get(DATA/"index.json")["unlabeled"]
    for i in USE:
        x,y,w,h=unl[i]["xywh"]
        if unl[i]["key"] in support:support[unl[i]["key"]][y:y+h,x:x+w]=True
    hits=[]
    def summarize(k,pts):
        x,y=pts.T
        return valid[k][y,x],support[k][y,x]
    def boxes(k,pts):
        x,y=np.maximum([0,0],pts.min(0)-10)
        u,v=np.minimum(images[k].shape[::-1],pts.max(0)+11)
        return list(map(int,[x,y,u-x,v-y]))
    screen=get(HOLD/"screen.json")
    checked(screen["inputs"])
    for hit in screen["hits"]:
        a,b=hit["a"],hit["b"]
        aa,bb,H=align(hit,lookup,images)
        va,ua=summarize(a,aa)
        vb,ub=summarize(b,bb)
        hits.append(dict(a=a,b=b,relation=hit["relation"],n=hit["inliers"],
                         valid_both=int((va&vb).sum()),support_both=int(((ua&vb)|(ub&va)).sum()),
                         box1=boxes(a,aa),box2=boxes(b,bb),pts1=aa.tolist(),pts2=bb.tolist()))
    return hits


def main():
    details=support()
    print('unlabeled',len(USE),details["fields"],details["papers"],details["quality"])
    print('budgets',[(k,len(v["papers"]),v["fields"]) for k,v in details["budgets"]["0"].items()])
    hits=inspect_matches()
    files=signature([HERE/"review.py",S32/"geometric_review.py",HOLD/"screen.json",DATA/"manifest.json"])
    out=dict(inputs=files,**details,checks=hits)
    p=HOLD/"review.json"
    if p.exists():assert out==get(p)
    else:put(p,out)
    print('correspondences',sum(t["n"] for t in hits),sum(t["valid_both"] for t in hits),
          sum(t["support_both"] for t in hits),[(t["a"],t["b"],t["valid_both"],t["support_both"])
              for t in hits if t["valid_both"]+t["support_both"]])


if __name__=="__main__":main()
