"""Stage only development data. Original and extra-paper labels have an identical layout."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parent))
from common import *
import io
import zipfile
from collections import Counter, defaultdict
import numpy as np
import cv2
from scipy import ndimage
from train_cu_decoder import PAPER, ADD
from train_cu_interfaces import training_examples
from train_cu_links import data
from cu_microscopy import source_fields
from grain_nn import read_gray, label_boundaries, labeled_region, optional_mask, pixel_area_nm2
from grain_splits import lineage, merge, check_label_splits
from audit_public_boundaries import SPLITS


def gray_pad(a):
    h,w=a.shape
    return np.pad(a,((0,192-h),(0,192-w)),mode="reflect")


def labeled(im,edge,valid,weak):
    h,w=im.shape
    assert 0<h<=192 and 0<w<=192 and valid.any()
    target=edge & valid
    masks=[np.pad(k,((0,192-h),(0,192-w))) for k in (target,valid,weak & target)]
    return np.stack([gray_pad(im),*masks]).astype("u1")


def fields():
    base=DATA/"labels"
    samples=list(training_examples(base, control=False))
    from label192 import common192 as orig
    registry=check_label_splits(base,[("train",SPLITS['train']),("tune","tune")])
    sources=get(BOOK/"sources.json")
    merge(registry,lineage(source_fields(sources)))
    old=get(OLD/'screen.json')["inputs"]
    extra={}
    with zipfile.ZipFile(ADD) as z:
        spec=json.loads(z.read("dataset/manifest.json"))
        parents={r["id"]:r for r in spec["parents"]}
        for tile in spec["training_tiles"]:
            f=tile["parent"]
            parent=parents[f]
            key=f[5:]
            assert sources["fields"][key]["role"]=="train"
            a=np.load(io.BytesIO(z.read("fields/"+f+".npy")),allow_pickle=False)
            assert digest(a.tobytes())==sources["fields"][key]["pixels"]
            extra[tile["name"]]=(key,tile,parent,a)
    rows,images=[],[]
    inputs={}
    cuts=defaultdict(list)
    for name,doi,raw,contrast,mask in samples:
        if name in extra:
            key,meta,parent,image=extra[name]
            x,y,w,h=meta["field_xywh"]
            orig_hash=parent["source_sha256"]
        else:
            meta=get(base/"tiles"/name/"meta.json")
            key=meta["field"]
            orig_hash=meta["source_sha256"]
            image=read_gray(base/"fields"/key/"input/image.pgm")
            x0,y0=get(base/"fields"/key/"field.json")["xywh"][:2]
            x,y,w,h=meta["source_xywh"]
            x-=x0
            y-=y0
        assert old[key]["role"]=="train" and old[key]["doi"]==doi and old[key]["pixels"]==digest(image.tobytes()),key
        if key not in inputs:
            inputs[key]=image,doi,orig_hash
        cuts[key].append((x,y,w,h))
        rows.append(dict(key=key,tile=name,doi=doi,source=orig_hash,xywh=[x,y,w,h],pixels=digest(raw.tobytes())))
        images.append(labeled(raw,*mask))
    valrows,vals=[],[]
    for f in orig.field_sets("tune"):
        key=f["key"]
        im=read_gray(base/"fields"/key/"input/image.pgm")
        assert old[key]["role"]=="tune" and old[key]["pixels"]==digest(im.tobytes())
        for t in f["tiles"]:
            x,y,w,h=t["xywh"]
            sl=np.s_[y:y+h,x:x+w]
            m=get(base/"tiles"/t["id"]/"meta.json")
            valrows.append(dict(key=key,tile=t["id"],doi=f["doi"],source=m["source_sha256"],
                                xywh=t["xywh"],pixels=digest(im[sl].tobytes())))
            vals.append(labeled(im[sl],f["truth"][sl],f["valid"][sl],f["weak"][sl]))
    assert (len(images),len(vals))==(136,24)
    test_meta=[]
    with zipfile.ZipFile(PAPER) as z:
        for role in ["test","test_add"]:
            for t in json.loads(z.read("label192/splits.json"))[role]:
                m=json.loads(z.read("label192/tiles/"+t+"/meta.json"))
                test_meta.append(dict(doi=m["doi"],source=m["source_sha256"],key=m["field"]))
    test_meta.extend(dict(doi=r["doi"],source=r["source_sha256"],key=r["field"])
                     for r in source_fields(sources) if r["split"]=="test")
    for a,b in [(rows,valrows),(rows,test_meta),(valrows,test_meta)]:
        for k in ["key","source","doi","pixels"]:
            overlap={r[k] for r in a if k in r} & {r[k] for r in b if k in r}
            if overlap:raise ValueError((k,overlap))
    for items in [rows,valrows]:
        assert len({r["pixels"] for r in items})==len(items)
    unused,unrows=[],[]
    # Keep image context entirely disjoint from the annotated rectangles.
    # Exclude near-uniform insets, printed text and highly saturated backgrounds.
    for key,(im,doi,orig_hash) in sorted(inputs.items()):
        H,W=im.shape
        excluded=np.zeros((H,W),bool)
        for x,y,w,h in cuts[key]:
            excluded[max(0,y-8):y+h+8,max(0,x-8):x+w+8]=True
        candidates=[]
        for y in range(0,H-191,48):
            for x in range(0,W-191,48):
                tile=im[y:y+192,x:x+192]
                if excluded[y:y+192,x:x+192].any():continue
                if (np.mean((tile<4)|(tile>251))>.03 or tile.std()<6 or
                    (np.abs(np.diff(tile.astype("f"),axis=1))>115).mean()>.015):continue
                if np.count_nonzero(tile.reshape(4,48,4,48).std((1,3))<2)>2:continue
                candidates.append((digest(tile.tobytes()),x,y))
        n=0
        for sig,x,y in sorted(candidates):
            if excluded[y:y+192,x:x+192].any():continue
            excluded[y:y+192,x:x+192]=True
            unrows.append(dict(key=key,doi=doi,source=orig_hash,xywh=[x,y,192,192],pixels=sig))
            unused.append(im[y:y+192,x:x+192].copy())
            n+=1
            if n==6:break
    if len({r["pixels"] for r in unrows+rows+valrows})!=len(unrows+rows+valrows):
        raise ValueError("Duplicate image")
    if len(unused)<8:raise ValueError("Check support images")
    np.save(DATA/"train.npy",np.stack(images),allow_pickle=False)
    np.save(DATA/"tune.npy",np.stack(vals),allow_pickle=False)
    np.save(DATA/"unlabeled.npy",np.stack(unused),allow_pickle=False)
    info=dict(train=rows,tune=valrows,unlabeled=unrows,heldout_metadata=test_meta)
    put(DATA/"index.json",info)
    for role,a in info.items():
        print(role,len(a),len(set(r["key"] for r in a)),len(set(r["doi"] for r in a)),flush=True)


def synth():
    train,tune=data(Path("target/verification-0.4.32"))
    files={}
    for role,items in [("train",train),("tune",tune)]:
        target=DATA/("sim-"+role)
        target.mkdir(exist_ok=True)
        for row in items:
            assert row["split"]==role
            raw=read_gray(row["path"]/"image.pgm")
            roi,valid,truth=labeled_region(row)
            weak=optional_mask(row["path"]/"weak.pgm",raw.shape)
            assert int(truth.max())<65536
            f=target/(row["id"]+".npz")
            np.savez_compressed(f,gray=raw,labels=truth.astype("<u2"),valid=valid,
                                weak=weak&valid&label_boundaries(truth),area=pixel_area_nm2(row))
            files[str(f)]=sha(f)
        print(role,len(items),flush=True)
    put(DATA/"synth.json",files)


if __name__=="__main__":
    DATA.mkdir(exist_ok=True,parents=True)
    if (DATA/"manifest.json").exists():raise FileExistsError("Protected study set")
    cv2.setNumThreads(1)
    fields()
    synth()
    inputs=signature([DATA/n for n in ['train.npy','tune.npy','index.json','unlabeled.npy','synth.json']])
    protected=get(BOOK/"freeze.json")["inputs"]
    for line in read("dist/Cu-grain-0.4.33-SHA256.txt").splitlines():
        h,name=line.split("  ",1)
        protected["dist/"+name]=h
    for line in read("dist/Cu-grain-0.4.32-SHA256.txt").splitlines():
        parts=line.split()
        if len(parts)==2 and Path("dist",parts[-1]).is_file():
            protected["dist/"+parts[-1]]=parts[0]
    checked(protected)
    put(DATA/"manifest.json",dict(inputs=inputs,protected=protected,created=now(),
                                      source=sha(HERE/"prepare.py")))
    print("Data manifest",sha(DATA/"manifest.json"))
