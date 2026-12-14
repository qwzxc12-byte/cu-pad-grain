"""Review line placement against the source, never against a model response."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from blind.trace import *
from scipy.ndimage import gaussian_filter,gaussian_filter1d,map_coordinates,distance_transform_edt
from skimage.morphology import skeletonize


def audit_trace(key):
    root,r,raw=lines.load(key)
    w=h=192
    xy=np.array(r["context_offset"])
    p=root/"blind"
    md=HOME/"lines"/(key+".txt")
    assert sha(p/"design.txt")==sha(md)
    assert digest(raw.tobytes())==r["context_hash"]
    valid,truth,weak,unsure,cu=[crop(p/(name+".png"))>0 for name in ("valid","boundary","weak","uncertain","cu")]
    assert np.array_equal(cu&~unsure,valid) and not np.any(weak&~truth)
    checks=get(p/"stats.json")
    assert not checks["warnings"]
    for x,y in checks["open_ends"]:
        assert f"# open end {x},{y} " in read(md)
    recon=np.zeros((h,w),np.uint8)
    draws=recon.copy()
    sm=gaussian_filter(raw.astype(np.float32),1.2)
    src=gaussian_filter(raw.astype(np.float32),.85)
    results=[]
    for kind,radius,pts,n in lines.parse(md):
        if kind not in ("W","S"):continue
        assert radius in (0,1,2)
        base=lines.snap(pts+xy,sm,0)
        path=lines.snap(pts+xy,sm,radius)
        for x,t in [(path,recon),(base,draws)]:
            cv2.polylines(t,[np.rint(x-xy).astype(np.int32)],False,1,1,cv2.LINE_8)
        direction=gaussian_filter1d(np.gradient(path,axis=0),1.2,axis=0,mode="nearest")
        normal=direction[:,::-1]*np.array([-1.,1.])
        normal/=np.maximum(1.e-6,np.linalg.norm(normal,axis=1,keepdims=True))
        u,v=np.rint(path-xy).astype(int).T
        ok=(u>=0)&(v>=0)&(u<w)&(v<h)
        ok&=valid[v.clip(0,h-1),u.clip(0,w-1)]
        if len(path)>5:ok[:1]=ok[-1:]=False
        def contrast(t):
            x,y=(path+t*normal).T
            return map_coordinates(src,[y,x],order=1,mode="nearest")
        left=np.mean([contrast(z) for z in (-1.5,-2.5)],axis=0)
        right=np.mean([contrast(z) for z in (1.5,2.5)],axis=0)
        change=(right-left)[ok]
        d=dict(line=n,kind=kind,n=int(ok.sum()),length=round(float(np.linalg.norm(np.diff(path,axis=0),axis=1).sum()),2))
        if change.size:
            d.update(contrast=float(np.median(np.abs(change))),
                     direction=float(max(np.mean(change>0),np.mean(change<0))),
                     shift=float(np.median(np.linalg.norm((path-base)[ok],axis=1))))
        results.append(d)
    assert np.array_equal(skeletonize(recon>0)&cu,truth)
    unshifted=skeletonize(draws>0)&cu&valid
    y=truth&valid
    distances=np.hstack((distance_transform_edt(~unshifted)[y],distance_transform_edt(~y)[unshifted]))
    info=dict(valid=int(valid.sum()),count=int(y.sum()),weak=int((weak&y).sum()),unsure=int(unsure.sum()),
              open_tips=checks["open_ends"],paths=len(results),revisions=len(list((root/"edits").glob("*.txt"))),
              within1=float((distances<=1).mean()),within2=float((distances<=2).mean()),line_review=results)
    for c in "SW":
        scores=[v["contrast"] for v in results if v["kind"]==c and v.get("n")]
        info[c]=float(np.median(scores)) if scores else None
    return info


def review():
    area=get(D/"areas.json")
    checked(area["inputs"])
    return {k:audit_trace(k)for k in area["tiles"]}


if __name__=="__main__":
    data=review()
    for k,r in data.items():
        print(k,*(round(v,2) if v is not None else "-" for v in (r["S"],r["W"],r["within1"],r["within2"])),
              "review",[(v["line"],round(v["contrast"],1),round(v["direction"],2))for v in r["line_review"]
                         if v["n"]>=8 and ((v["contrast"]<4 if v["kind"]=="W" else v["contrast"]<7) or v["direction"]<.67)])
    if not (D/"labels.json").is_file():put(D/"line-review.json",data)
