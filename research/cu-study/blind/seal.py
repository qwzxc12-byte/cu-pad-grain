"""No model imports. Assemble the two supplemental strata, record reading provenance and lock."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from blind.check import *
from statistics import median


def strata(name):
    return "known-source" if name.startswith("Lin") else "unseen-sources"


def make_regions(area):
    meta,frames,tiles,sources=source_data()
    assert tiles==area["tiles"]
    data={}
    for k,im in frames.items():
        valid,weak,truth,core,initial,unc=[np.zeros(im.shape,bool)for _ in range(6)]
        info=[]
        for tile,r in tiles.items():
            if r["field"]!=k:continue
            x,y,w,h=r["source_xywh"]
            region=np.s_[y:y+h,x:x+w]
            assert not core[region].any()
            core[region]=True
            folder=TILES/tile/"blind"
            for name,a in [("boundary",truth),("weak",weak),("valid",valid),("uncertain",unc)]:
                a[region]=crop(folder/(name+".png"))>0
            rough=np.zeros((h,w),np.uint8)
            for kind,radius,pts,n in lines.parse(folder/"design.txt"):
                if kind not in "SW":continue
                a=lines.snap(pts,None,0)
                cv2.polylines(rough,[np.rint(a).astype(np.int32)],False,1,1,cv2.LINE_8)
            initial[region]=skeletonize(rough>0)&(crop(folder/"cu.png")>0)
            assert digest(im[region].tobytes())==r["pixels"]
            info.append(dict(id=tile,xywh=r["source_xywh"]))
        assert (valid<=core).all() and not np.any(weak&~truth)
        assert (core==valid|unc).all()
        assert digest(im.tobytes())==area["meta"][k]["pixels"]
        data[k]=dict(raw=im,core=core,valid=valid,truth=truth,weak=weak,uncertain=unc,initial=initial,roi=np.ones_like(core),
                     doi=meta[k]["doi"],tiles=info,key=k,group=strata(k))
    return data


def counts(data,readings,group):
    rows=[r for r in data.values() if r["group"]==group]
    seen=[t["id"] for v in rows for t in v["tiles"]]
    values=[readings[t]for t in seen]
    snap={c:float(median(v["contrast"]for r in values for v in r["line_review"] if v["kind"]==c and v["n"])) for c in "SW"}
    sm=lambda k:sum(v[k]for v in values)
    a=dict(papers=len({r["doi"]for r in rows}),fields=len(rows),tiles=len(seen),names=seen,
           area=len(seen)*192*192,valid=sm("valid"),uncertain=sm("unsure"),boundary=sm("count"),weak=sm("weak"),
           paths=sm("paths"),tips=sum(len(v["open_tips"])for v in values),line_contrast=snap)
    assert sum(int((v["truth"]&v["valid"]).sum())for v in rows)==a["boundary"]
    assert sum(int((v["weak"]&v["valid"]).sum())for v in rows)==a["weak"]
    return a


def load_sealed():
    summary=get(D/"labels.json")
    checked(summary["inputs"])
    area=get(D/"areas.json")
    checked(area["inputs"])
    data=make_regions(area)
    assert all(summary["counts"][grp]==counts(data,get(D/"line-review.json"),grp) for grp in summary["counts"])
    return data


def main():
    path=D/"labels.json"
    if path.exists():
        print("Verified",len(load_sealed()))
        return
    assert not (HERE/"v37/freeze.json").exists()
    area=get(D/"areas.json")
    assert sorted((x["prior"],x["inliers"])for x in area["overlap"]["flags"])==[
        ("new-ma15030937-f9a",376),("new-ma15030937-f9b",434)]
    figures=make_regions(area)
    readings=review()
    assert readings==get(D/"line-review.json")
    stamp=signature([Path(__file__).resolve(),D/"areas.json",D/"line-review.json",HOME/"trace.py",HOME/"check.py"])
    for key in area["tiles"]:
        source=HOME/"lines"/(key+".txt")
        folder=TILES/key
        history=[json.loads(x)for x in read(folder/"timeline.jsonl").splitlines()]
        assert history[-1]["sha256"]==sha(source)
        for entry in history:assert entry["sha256"]==sha(folder/"edits"/entry["filename"])
        files=[source,folder/"timeline.jsonl",*sorted((folder/"blind").glob("*")),*sorted((folder/"edits").glob("*.txt"))]
        stamp.update(signature(files))
    result={group:counts(figures,readings,group)for group in ("unseen-sources","known-source")}
    assert [(v["papers"],v["tiles"])for v in result.values()]==[(3,8),(1,4)]
    print(json.dumps(result,ensure_ascii=False))
    put(path,dict(utc=now(),inputs=stamp,counts=result,reader="single Codex reading, revised without predictions",
                  grain_ids=False,official_split=False,version="0.4.37 supplemental, held out"))
    print("Sealed",sha(path),len(load_sealed()))


if __name__=="__main__":main()
