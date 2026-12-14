"""Fingerprint and visually audit public sources without inference on the new panels."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parent))
from common import *
import itertools
import io
import zipfile
from collections import Counter
from PIL import Image
import numpy as np
import cv2

HOLD=OUT/"hold"
S32=Path("target/runtime/study32")


def crop(path,rect=None):
    with Image.open(path) as im:
        if rect:
            x,y,w,h=rect
            assert 0<=x<x+w<=im.width and 0<=y<y+h<=im.height
            im=im.crop((x,y,x+w,y+h))
        return np.asarray(im.convert('L')).copy()


def local_panels():
    spec=get(HERE/"heldout.json")["tiles"]
    sources=get(S33/"sources.json")
    book,images={},{}
    originals={}
    for key,r in spec.items():
        entry=sources[r["src"]]
        uri,caption=entry["figs"][r["figure"]]
        assert any("creativecommons.org/licenses/by/4.0/" in s for s in entry["license"])
        path=S33/"raw"/uri.split("/")[-1]
        picture=crop(path,r["xywh"])
        pts=set()
        for label,pairs in r["pairs"].items():
            assert label in ("same","weak","clear","band")
            for x,y,u,v in pairs:
                for a,b in ((x,y),(u,v)):
                    assert 0<=a<picture.shape[1] and 0<=b<picture.shape[0]
                pair=tuple(sorted(((x,y),(u,v))))
                assert pair not in pts and pair[0]!=pair[1]
                pts.add(pair)
        originals[path.as_posix()]=sha(path)
        book[key]=dict(doi=entry["doi"],role="local-probe",kind="contrast",url=uri,
                       panel=r["panel"],figure=r["figure"],xywh=r["xywh"],source=sha(path),
                       authors=entry["authors"],license="https://creativecommons.org/licenses/by/4.0/",
                       title=entry["title"][0],pixels=digest(picture.tobytes()),shape=picture.shape)
        images[key]=picture
    return book,images,originals


def inventory(fields):
    _,raw=fields()
    meta=get(OLD/"screen.json")["inputs"]
    with zipfile.ZipFile("dist/Cu-grain-label192-dataset.zip") as z:
        for k,r in meta.items():
            if r["kind"]=="unreviewed":
                raw[k]=crop(io.BytesIO(z.read(f"label192/fields/{k}/input/image.pgm")))
    with zipfile.ZipFile("dist/Cu-grain-training-dataset-add900.zip") as z:
        for r in json.loads(z.read("dataset/manifest.json"))["parents"]:
            k=r["folder"].split("/")[-1]
            key="add900-"+k
            if key not in meta:continue
            f=f"prepared/{k}/input/image.pgm"
            raw[key]=(crop(io.BytesIO(z.read(f))) if f in z.namelist()
                      else crop(io.BytesIO(z.read(r["source_path"])),r["xywh"]))
    for k,r in meta.items():
        if r["kind"]=="new":
            raw[k]=crop(S33/"raw"/(r["figure"]+".png"),r["xywh"])
        assert r["pixels"]==digest(raw[k].tobytes()),k
    info,photos,files=local_panels()
    assert not set(x["doi"] for x in meta.values())&set(x["doi"] for x in info.values())
    assert not set(x["pixels"] for x in meta.values())&set(x["pixels"] for x in info.values())
    assert len(set(x["pixels"] for x in info.values()))==len(info)
    keep=get(DATA/"index.json")
    assert not set(x["source"] for role in keep.values() for x in role)&set(files.values())
    assert len(raw)==len(meta)==141
    return {**meta,**info},{**raw,**photos},files


def main():
    sys.path.insert(0,str(S32.resolve()))
    from geometric_audit import fields,features,CONFIG,match,controls,rank
    cv2.setNumThreads(1)
    cv2.ocl.setUseOpenCL(False)
    cv2.setRNGSeed(CONFIG["seed"])
    meta,images,source=inventory(fields)
    print('fields',len(meta),Counter(v["role"] for v in meta.values()),flush=True)
    cache={k:(features(arr),features(np.fliplr(arr))) for k,arr in images.items()}
    control=controls(meta,images,cache)
    tally=Counter()
    hits=[]
    for x,y in itertools.combinations(meta,2):
        a,b=meta[x],meta[y]
        if a["role"]==b["role"] and 'local-probe'!=a["role"]:continue
        if "unused" in (a["role"],b["role"]) and "local-probe" not in (a["role"],b["role"]):continue
        flag=" / ".join(sorted([a["role"],b["role"]]))
        tally[flag]+=1
        candidate=max((match(cache[x][0],v,bool(j)) for j,v in enumerate(cache[y])),key=rank)
        if candidate["inliers"]>=CONFIG["report_inliers"]:
            hits.append(dict(a=x,b=y,relation=flag,**candidate))
        if sum(tally.values())%500==0:print(sum(tally.values()),len(hits),flush=True)
    inputs=signature([HERE/"heldout.json",HERE/"audit.py",S33/"sources.json",OLD/"screen.json",
                      S32/"geometric_audit.py",S32/"checkepochs.py",DATA/"manifest.json"])
    file=HOLD/"screen.json"
    record=dict(inputs={**inputs,**source},config=CONFIG,controls=control,tally=tally,
                hits=sorted(hits,key=rank,reverse=True),
                new={k:dict(**v,keypoints=len(cache[k][0][0])) for k,v in meta.items() if v["role"]=="local-probe"})
    if file.exists():
        assert json.dumps(get(file),sort_keys=True)==json.dumps(record,sort_keys=True)
    else:
        put(file,record)
    print(tally,"controls",sum(r["review"] for r in control),"/",len(control),
          "flags",len(hits),"review",[(x["a"],x["b"],x["inliers"]) for x in hits if x["review"]],flush=True)


if __name__=="__main__":main()
