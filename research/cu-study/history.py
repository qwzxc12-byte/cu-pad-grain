"""Explain old product choices from archived data. No new model is read or tuned."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parent))
from predict import *
from collections import defaultdict
from grain_annotation import trained_model
from evaluate_cu33 import MODELS
from grain_contours import contours
from grain_links import refine_regions,link_scores
from r3_pair import segment

D=OUT/"history"
KEY=signature([HERE/"history.py",HERE/"predict.py",HERE/"score.py",OLD/"summary.json",BOOK/"freeze.json"])
ID=digest(json.dumps(KEY,sort_keys=True).encode("utf8"))


def historical_fields():
    # Locked published regression reference. No extraction or update of previous files.
    rule.ROOT=(OLD/"field-source").resolve()
    from audit_public_boundaries import SPLITS
    fs=rule.field_sets(SPLITS["test"])
    assert len(fs)==14 and len({x["doi"] for x in fs})==7
    for f in fs:
        f["raw"]=read_gray(rule.ROOT/"fields"/f["key"]/"input/image.pgm")
    return fs


def run(phase,model,fs,records):
    links=model.grain_links
    for f in fs:
        name=f["key"]
        roi=f["roi"]
        raw=f["raw"]
        start=perf_counter()
        with np.load(OLD/"test"/phase/(name+".npz"),allow_pickle=False) as z:
            assert str(z["model"])==model.starting_checkpoint_sha256
            prob=z["ds"]
            saved=z["labels"]
        key=map_identity(raw,ID,tag=phase,source=digest(prob.tobytes()))
        path=D/phase/(name+".npz")
        if path.exists():
            card=read_npz(path,key)
        else:
            base=segment(prob,raw,roi)
            if phase=="cu32":
                # No fallback, only as a counterfactual, using the archived multi-scale head.
                direct=refine_regions(base,link_scores(links,raw))
                card=dict(base=base,unguarded=direct)
            else:
                cn=contours(links.cu_contour,raw)
                mix=np.clip(.55*prob+.45*cn,0,1)
                card=dict(base=base,cn=cn,mix=mix)
            write_npz(path,key=key,**card)
        for k,v in card.items():
            if k in ("cn","mix"):
                records[phase+"-"+k+"-raw"].append(evaluate_map(f,raw_map(v,roi),False))
            else:
                records[phase+"-"+k].append(evaluate_map(f,label_boundaries(v),False))
        records[phase+"-route"].append(dict(key=name,route=get(OLD/"summary.json")["real"]["models"][phase]["routes"][name]["route"],
             diff_base=int((label_boundaries(card["base"])!=label_boundaries(saved)).sum()),
             diff_unguarded=int((label_boundaries(card["unguarded"])!=label_boundaries(saved)).sum()) if phase=="cu32" else None))
        print(phase,name,round(perf_counter()-start,2),"s",flush=True)


def main():
    settings(SEEDS[0])
    assert not torch.cuda.is_initialized()
    doc=get(OLD/"summary.json")
    for tag,p in MODELS.items():assert sha(p)==doc["real"]["models"][tag]["sha256"]
    rows=defaultdict(list)
    fs=historical_fields()
    for phase in ["cu32","cu33"]:
        print("load",phase,now(),flush=True)
        m,_=trained_model(MODELS[phase],"cpu",fingerprint=True)
        run(phase,m,fs,rows)
        del m
        gc.collect()
    for tag in MODELS:
        for f in fs:
            with np.load(OLD/"test"/tag/(f["key"]+".npz"),allow_pickle=False) as z:
                y=z["labels"]
                prob=z["ds"]
                assert str(z["model"])==doc["real"]["models"][tag]["sha256"]
            rows[tag+"-ds-raw"].append(evaluate_map(f,raw_map(prob,f["roi"]),False))
            rows[tag+"-final"].append(evaluate_map(f,label_boundaries(y),True))
    data={k:aggregate(v) for k,v in rows.items() if not k.endswith("-route")}
    for tag in MODELS:
        for k,v in doc["real"]["models"][tag]["paper_macro"].items():
            assert abs(data[tag+"-final"]["macro"][k]-v)<1.e-12
    assert not torch.cuda.is_initialized()
    put(D/"summary.json",dict(at=now(),inputs=KEY,records=data,routes={k:v for k,v in rows.items() if k.endswith("-route")}))
    print({k:round(v["macro"]["f1"]*100,2) for k,v in data.items()})


if __name__=="__main__":main()
