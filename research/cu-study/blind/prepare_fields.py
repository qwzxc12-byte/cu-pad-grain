"""Reserve eight held-out areas and 12 masks before reading model predictions."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from audit import *
from collections import Counter
from PIL import Image

HOME=HERE/"blind"
D=HOLD/"blind"
TILES=D/"tiles"
CONFIGURATION=HOME/"spec.json"


def source_data():
    s=get(CONFIGURATION)
    pairs,images,files=local_panels()
    src=s["meta"]
    new=D/src["file"]
    assert sha(new)==src["sha256"] and src["doi"] not in {v["doi"]for v in pairs.values()}
    meta={}
    frame={}
    tiles={}
    for key,r in s["fields"].items():
        if key.startswith('Lin'):
            p=meta[key]={**src,"xywh":r["xywh"],"panel":r["panel"],"role":"local-probe"}
            a=frame[key]=crop(new,r["xywh"])
        else:
            p=meta[key]=pairs[key]
            a=frame[key]=images[key]
        p['pixels']=digest(a.tobytes())
        height,width=a.shape
        assert [width,height]==p['xywh'][2:4]
        keep=np.zeros(a.shape,bool)
        for i,(x,y) in enumerate(r["offsets"],1):
            k=key+str(i)
            t=a[y:y+192,x:x+192]
            assert t.shape==(192,192) and not keep[y:y+192,x:x+192].any()
            keep[y:y+192,x:x+192]=True
            ox=min(x,16)
            oy=min(y,16)
            c=a[y-oy:y+208,x-ox:x+208].copy()
            tiles[k]=dict(field=key,doi=p["doi"],source_xywh=[x,y,192,192],
                          context_offset=[ox,oy],context_hash=digest(c.tobytes()),pixels=digest(t.tobytes()))
    assert len(meta)==len(frame)==8 and len({x['doi'] for x in meta.values()})==4
    assert len({x['pixels'] for x in tiles.values()})==len(tiles)==12
    return meta,frame,tiles,files


def screen(meta,frame):
    sys.path.insert(0,str(S32.resolve()))
    from geometric_audit import fields,features,CONFIG,match,rank
    cv2.setNumThreads(1)
    cv2.ocl.setUseOpenCL(False)
    cv2.setRNGSeed(CONFIG["seed"])
    prior,images,files=inventory(fields)
    lin=["LinA","LinB"]
    assert len(prior)==151
    # These were unlabelled crops from the same paper as three regression fields.
    origins={k:r["role"] for k,r in prior.items() if r["doi"]==meta["LinA"]["doi"]}
    assert Counter(origins.values())==Counter(test=3,unused=5)
    assert {meta[k]["doi"] for k in meta if k not in lin}.isdisjoint(r["doi"]for r in prior.values()if r["role"]!="local-probe")
    with zipfile.ZipFile("dist/Cu-grain-label192-dataset.zip") as z:
        for k in lin:
            name="new-ma15030937-f9"+meta[k]['panel']
            assert origins[name]=="unused"
            f=json.loads(z.read("label192/fields/"+name+"/field.json"))
            x,y,w,h=meta[k]['xywh']
            sx,sy,_,_=f["xywh"]
            assert np.array_equal(images[name][y-sy:y-sy+h,x-sx:x-sx+w],frame[k])
            meta[k]["role"]="same-test-doi-new-mask"
            meta[k]["parent"]=name
    assert not {meta[k]["pixels"] for k in lin} & {r["pixels"]for r in prior.values()}
    new={k:(features(frame[k]),features(np.fliplr(frame[k])))for k in lin}
    hist=Counter()
    flags=[]
    for key,a in list(images.items())+[(lin[0],frame[lin[0]])]:
        pa=features(a)
        for k in lin:
            if k==key:continue
            v=max((match(pa,f,bool(j))for j,f in enumerate(new[k])),key=rank)
            hist[v["inliers"]]+=1
            if v["inliers"]>=CONFIG["report_inliers"]:
                flags.append(dict(k=k,prior=key,**v))
    assert sum(hist.values())==303
    return dict(same_paper=origins,comparisons=sum(hist.values()),histogram={str(k):v for k,v in sorted(hist.items())},flags=flags,config=CONFIG)


def main():
    lock=D/"areas.json"
    if lock.is_file():
        checked(get(lock)["inputs"])
        print("Already reserved",len(get(lock)["tiles"]))
        return
    meta,frame,tiles,files=source_data()
    overlap=screen(meta,frame)
    print("overlap",overlap["histogram"],[(x['k'],x['prior'],x['inliers']) for x in overlap['flags']])
    inputs=signature([Path(__file__).resolve(),CONFIGURATION,HOME/"plan.md",D/get(CONFIGURATION)["meta"]["file"],
                      HOLD/"screen.json",HOLD/"lock.json",HERE/"heldout.json",HERE/"audit.py",S32/"geometric_audit.py",
                      TOOLS/"label192/GUIDE.md",TOOLS/"label192/label192.py",TOOLS/"label192/common192.py"])
    for k,r in tiles.items():
        root=TILES/k
        root.mkdir(exist_ok=True,parents=True)
        x,y,w,h=r["source_xywh"]
        ox,oy=r["context_offset"]
        a=frame[r["field"]][y-oy:y+h+16,x-ox:x+w+16]
        assert digest(a.tobytes())==r["context_hash"]
        put(root/"meta.json",r)
        Image.fromarray(a).save(root/"context.png")
        inputs.update(signature([root/"context.png",root/"meta.json"]))
    put(lock,dict(at=now(),meta=meta,tiles=tiles,overlap=overlap,inputs={**inputs,**files}))
    print(len(meta),len(tiles),list(tiles))


if __name__=="__main__":main()
