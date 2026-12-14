"""Frozen development assay on the four full fields. Never reads final photos."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from predict import *
from collections import defaultdict
from score import allowed
import traceback

D=OUT/"v34"
RUN=D/"fields"
META=signature([HERE/n for n in ["predict.py","v34/fields.py","v34/field-plan.md","score.py"]])
LOCK=digest(json.dumps(META,sort_keys=True).encode("utf8"))


def fit_regions(f,p,c):
    t=perf_counter()
    y=calibrated(p,f["roi"],c)
    return y,perf_counter()-t


def one(ident,fields,d4,legacy):
    folder=D/ident
    desc=get(folder/"run.json")
    result=RUN/ident/"dev.json"
    specs=dict(d4=d4,legacy=legacy,model=desc["sha256"],inputs=META)
    if result.is_file():
        saved=get(result)
        if specs!=saved["spec"]:raise ValueError("Changed run "+ident)
        checked(saved["files"])
        return saved
    print(now(),"full",ident,"D4",d4,"R3",legacy,flush=True)
    t0=now()
    m,cut=load_model(folder,"cuda")
    torch.cuda.reset_peak_memory_stats()
    rows=defaultdict(list)
    errors=[]
    performance={}
    files=[]
    for f in fields:
        key=f["key"]
        path=RUN/ident/(key+".npz")
        files.append(path)
        opts=dict(study=LOCK,d4=d4,legacy=legacy,cut=cut)
        token=map_identity(f["raw"],specs["model"],**opts)
        if path.exists():
            rec=read_npz(path,token)
            speed=json.loads(str(rec.pop("times")))
        else:
            t=perf_counter()
            prob=tiled(m,f["raw"],events=errors)
            speed=dict(forward=perf_counter()-t)
            p=prob[0]
            y,speed["grow"]=fit_regions(f,p,cut)
            z=y if cut==.30 else fit_regions(f,p,.30)[0]
            rec=dict(prob=p,tuned=y,common=z)
            if d4:
                t=perf_counter()
                many,sd=views(m,f["raw"],8,events=errors,first=prob)
                speed["extra7"]=perf_counter()-t
                aug,speed["grow_aug"]=fit_regions(f,many[0],cut)
                rec.update(ttap=many[0],sd=sd[0],d4=aug)
            if legacy:
                from r3_pair import segment
                t=perf_counter()
                ids=segment(p,f["raw"],f["roi"])
                speed["pair"]=perf_counter()-t
                rec["r3"]=ids
            write_npz(path,key=token,**rec,times=json.dumps(speed))
        performance[key]=speed
        for k in ("raw","common","tuned","d4","r3"):
            if k=="raw":
                edge=raw_map(rec["prob"],f["roi"])
            elif k in rec:
                labels=rec[k]
                if (labels[~f["roi"]]!=0).any():raise ValueError("outside ROI")
                edge=label_boundaries(labels)
            else:continue
            rows[k].append(evaluate_map(f,edge,full=False))
    values={k:aggregate(v) for k,v in rows.items()}
    out=dict(spec=specs,begin=t0,end=now(),id=ident,cut=cut,records=values,times=performance,
             events=errors,files=signature(files),cuda_mib=torch.cuda.max_memory_allocated()/2**20)
    put(result,out)
    print(ident,{k:round(v["macro"]["f1"]*100,2) for k,v in values.items()},flush=True)
    del m
    gc.collect()
    torch.cuda.empty_cache()
    return out


def main():
    checked(get(D/"design.json")["files"])
    settings(SEEDS[0])
    matched=get(D/"matched.json")
    summary=get(D/"summary.json")
    fields=dev_fields()
    top=summary["ranking"][0]
    paired={"ds",top,"hybrid","segformer"}
    keys={ident for row in summary["rows"].values() for ident in row["ids"]}
    ids=sorted(keys|{r["id"] for a in matched["rows"].values() for r in a})
    import random
    random.Random(136123).shuffle(ids)
    rows={}
    for ident in ids:
        try:
            first=ident.endswith(str(SEEDS[0])) and ident in keys
            row=one(ident,fields,first,first and ident.split("-")[0] in paired)
            rows[ident]={k:v["macro"] for k,v in row["records"].items()}
        except Exception as e:
            log(RUN/"error.jsonl",dict(at=now(),id=ident,trace=traceback.format_exc()[-2000:]))
            raise
    result={}
    for a,cfg in summary["rows"].items():
        block={}
        for k in ["raw","common","tuned","d4","r3"]:
            rs=([rows[t["id"]][k] for t in matched["rows"][a]] if k=="common" else
                [rows[i][k] for i in cfg["ids"] if k in rows[i]])
            if not rs:continue
            block[k]=dict(n=len(rs),mean={m:float(np.mean([r[m] for r in rs])) for m in rs[0]},
                          sd={m:float(np.std([r[m] for r in rs],ddof=1)) for m in rs[0]} if len(rs)>1 else None)
        result[a]=block
    for a in result:
        result[a]["eligible"]=allowed(result[a]["tuned"]["mean"],result["ds"]["tuned"]["mean"])
    put(RUN/"summary.json",dict(at=now(),meta=META,per_run=rows,table=result,paired=sorted(paired)))
    print("field evaluation completed",len(rows),flush=True)


if __name__=="__main__":main()
