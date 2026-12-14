"""Run the historical geometric overlap check for FSE cameras of the low-angle field."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from paired.diagnostic import *
from audit import inventory,S32


def main():
    sys.path.insert(0,str(S32.resolve()))
    from geometric_audit import fields,features,CONFIG,match,rank
    cv2.setNumThreads(1)
    cv2.ocl.setUseOpenCL(False)
    cv2.setRNGSeed(CONFIG["seed"])
    meta,images,source=inventory(fields)
    d=get(DIR/"source-review.json")
    assert d["old"]["doi"] in {r["doi"]for r in meta.values()}
    assert d["thin"]["doi"] not in {r["doi"]for r in meta.values()}
    with np.load(DIR/"thin.npz",allow_pickle=False) as z:
        raw={k:z[k] for k in z.files if k not in ("bc","SE")}
    assert len(raw)==6 and len(meta)==151
    assert not {r['pixels'] for r in meta.values()} & {digest(x.tobytes()) for x in raw.values()}
    assert all(d["thin"]["signal"][k]["pixel_hash"]==digest(x.tobytes())for k,x in raw.items())
    pairs={}
    for k,x in raw.items():
        pairs[k]=(features(x),features(np.fliplr(x)))
    records=[]
    matches=Counter()
    for key,x in images.items():
        old=features(x)
        for channel,pair in pairs.items():
            m=max((match(old,obj,bool(j))for j,obj in enumerate(pair)),key=rank)
            matches[m["inliers"]]+=1
            if m["inliers"]>=CONFIG["report_inliers"]:
                records.append(dict(channel=channel,key=key,role=meta[key]["role"],**m))
    proof=signature([Path(__file__).resolve(),DIR/"source-review.json",DIR/"thin.npz",S32/"geometric_audit.py",
                     OUT/"hold/screen.json",HERE/"audit.py"])
    rec=dict(channels=list(pairs),prior=len(images),pairs=sum(matches.values()),hist={str(k):v for k,v in matches.items()},
             config=CONFIG,flags=records,inputs=proof)
    if (DIR/"overlap.json").exists():assert get(DIR/"overlap.json")==json.loads(json.dumps(rec))
    else:put(DIR/"overlap.json",rec)
    print("Compared",rec["pairs"],"threshold",CONFIG["report_inliers"],"tally",matches,"flags",len(records))
    print([(r["key"],r["channel"],r["inliers"]) for r in records[:10]])


if __name__=="__main__":main()
