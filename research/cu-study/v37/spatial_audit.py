"""Reopen test rasters and count every archived hit with explicit neighborhoods. No training or tuning."""
from pathlib import Path
import sys,os
os.environ["CUDA_VISIBLE_DEVICES"]="-1"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37.contrasts import *
from v37.review_counts import outline,near,rates
from history import historical_fields
from skimage.morphology import skeletonize
from collections import Counter
import csv

ROOTCHECK=REG/"raster-qa"
SIZE=np.count_nonzero


def one_step(a):
    result=a.copy()
    result[1:]|=a[:-1];result[:-1]|=a[1:]
    result[:,1:]|=a[:,:-1];result[:,:-1]|=a[:,1:]
    return result


def cache_fields():
    items=historical_fields()
    for f in items:
        y=f["truth"]&f["valid"]
        f["full"]=y&f["core"]
        f["weak_line"]=f["full"]&f["weak"]
        f["near2"]=near(y)
        f["near1"]=one_step(y)
        f["expected"]=[SIZE(f["full"]),SIZE(f["weak_line"]),SIZE(f["core"]&f["valid"]),SIZE(f["core"])]
    return items


def verify_boundary(f,mask,expect):
    assert mask.shape==f["raw"].shape and mask.dtype==bool
    p=mask&f["valid"]
    q=p&f["core"]
    a=near(p)
    t,w,v,h=f["expected"]
    values=[int(z)for z in (SIZE(q&f["near2"]),SIZE(q),SIZE(f["full"]&a),t,SIZE(f["weak_line"]&a),w,v,h)]
    assert values==expect["counts"],(f["key"],values,expect["counts"])
    for key,value in rates(values).items():close(value,expect[key])
    if "counts1"in expect:
        short=[int(SIZE(q&f["near1"])),values[1],int(SIZE(f["full"]&one_step(p))),t]
        assert short==expect["counts1"][:4]
        close(prf(short)["f1"],expect["f1_1"])
    return values


def sources(k,entry,f):
    stage=entry["job"]["stage"]
    default=REG/"models"/k/(f["key"]+".npz")
    with np.load(default,allow_pickle=False)as z:
        for mode in entry["results"]:
            if mode=="raw":
                p=z["prob"];assert p.shape==f["raw"].shape and np.isfinite(p).all()
                mask=skeletonize(np.ascontiguousarray(np.logical_and(p>=.5,f["roi"])))
            else:
                if stage==36:
                    y=z[mode]
                elif mode=="primary"or(mode=="common"and entry["job"]["cut"]==.30):
                    y=z["labels"]
                else:
                    second=REG/"extra"/k/mode/default.name
                    with np.load(second,allow_pickle=False)as data:y=data["labels"]
                assert not np.any(y[~f["roi"]])and y.dtype.kind in "iu" and y.min()>=0
                mask=outline(y)
            yield mode,mask


def audit():
    plan,token=locked()
    integrity=get(REG/"complete.json")
    assert integrity["token"]==token
    checked(integrity["files"])
    fs=cache_fields()
    started=now()
    inputs=signature([Path(__file__).resolve(),HERE/"v37/review_counts.py",HERE/"v37/contrasts.py",REG/"complete.json",
                      OUT/"reports/0.4.37-fields.csv"])
    stamp=digest(json.dumps(inputs,sort_keys=True).encode())
    with (OUT/"reports/0.4.37-fields.csv").open(encoding="utf-8-sig",newline="")as sheet:
        csv_index={(q["id"],q["condition"],q["key"]):q for q in csv.DictReader(sheet)}
    assert len(csv_index)==7280
    tally=Counter()
    saved=[]
    for i,(k,r)in enumerate(plan["regression"].items()):
        entry=get(IDX/(k+".json"))
        assert r==entry["job"]
        checked(entry["inputs"])
        out=ROOTCHECK/(k+".json")
        if out.is_file():
            v=get(out)
            assert v["stamp"]==stamp and v["id"]==k
        else:
            for src in entry["inputs"]:checked(get(src)["files"])
            tested=Counter()
            for j,f in enumerate(fs):
                for mode,mask in sources(k,entry,f):
                    row=entry["results"][mode]["fields"][j]
                    assert row["key"]==f["key"] and row["doi"]==f["doi"]
                    nums=verify_boundary(f,mask,row)
                    exported=csv_index[(k,mode,f["key"])]
                    assert nums[:7]==[int(exported[b])for b in ("correct_prediction","predicted","ref_hit","ref","weak_hit","weak","valid")]
                    for m in ("f1","precision","recall","weak_recall","unique"):
                        close(row[m],float(exported[m])if exported[m]else None)
                    tested[mode]+=1
            v=dict(stamp=stamp,id=k,modes=dict(tested),at=now())
            put(out,v)
        assert all(n==14 for n in v["modes"].values())and set(v["modes"])==set(entry["results"])
        saved.append(out)
        tally.update(v["modes"])
        if (i+1)%27==0:print(i+1,sum(tally.values()),"verified",now(),flush=True)
    assert sum(tally.values())==7280
    put(ROOTCHECK/"complete.json",dict(token=token,inputs=inputs,files=signature(saved),from_maps=dict(tally),started=started,ended=now()))
    print("Verified all 7280 two-pixel and",sum(tally.values())-tally["raw"],"one-pixel counts",dict(tally))


if __name__=="__main__":audit()
