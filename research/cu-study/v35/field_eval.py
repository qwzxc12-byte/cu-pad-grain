"""Second-level full-image validation, first-seed transfer and product shortlist. Development only."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from fieldwork import *
from bench import sim_set
import random
from statistics import median

D=OUT/"v35"
F=D/"fields"
FILES=[HERE/n for n in ["v35/field-plan.md","v35/field_eval.py","fieldwork.py","predict.py","score.py","bench.py",
                         "v35/encoders.py","domain.py","metrology.py"]]
CORE=("hybrid","ds")
SIM=("supervised","teacher","sim","mixed","lowmix","simfine","style","align","randomize","stylemix","ssl","sslteacher")


def baseline(fs,stamp):
    from grain_annotation import boundary_scores
    out=F/"anchor"
    card=out/"base.json"
    if card.exists():
        value=get(card)
        assert value["token"]==stamp
        checked(value["files"])
        return value["evaluation"]
    model=source33("cuda")
    rows=[]
    cache=[]
    checks=[]
    seconds=[]
    saved=get(OLD/"tune/cu33/result.json")
    for i,f in enumerate(fs):
        assert f["key"]==saved["fields"][i]["key"]
        start=perf_counter()
        use,gate=route33(model,f)
        if use:raise RuntimeError("Unexpected route on v33 microscope validation")
        ds=boundary_scores(model,f["contrast"])
        p=prob33(model,f,ds)
        duration=perf_counter()-start
        path=out/(f["key"]+".npz")
        write_npz(path,p=p,ds=ds,seconds=duration,gate=gate)
        t=perf_counter()
        y=calibrated_pair(p,f)
        seconds.append(duration+perf_counter()-t)
        row=evaluate_map(f,edges(y),full=True)
        cache.append(path)
        with np.load(OLD/"tune/cu33"/(f["key"]+".npz"),allow_pickle=False) as z:
            saved_row=evaluate_map(f,edges(z["labels"]),full=True)
            checks.append(dict(id=f["key"],mismatch=int((edges(y)!=edges(z["labels"])).sum()),
                               probability_delta=float(np.max(np.abs(z["ds"]-ds)))))
        if saved_row["counts"]!=row["counts"]:
            raise ValueError("Cannot reproduce the original development baseline")
        rows.append(row)
        print("anchor",f["key"],checks[-1],flush=True)
    result=aggregate(rows)
    result.update(seconds=seconds,median=float(median(seconds)))
    assert abs(result["macro"]["f1"]-saved["paper_macro"]["f1"])<1e-10
    put(card,dict(token=stamp,checks=checks,files=signature(cache),evaluation=result))
    del model
    gc.collect()
    torch.cuda.empty_cache()
    return result


def setup():
    doc=get(D/"summary.json")
    checked(doc["inputs"])
    primary={a:doc["groups"][lst[0]]["ids"][0] for a,lst in doc["ranking"].items()}
    draw=int(get(OUT/"hold/lock.json")["budget"])
    use=[k for k,g in doc["groups"].items() if g["n"]==3 and g["draw"]==draw]
    ids=[i for k in use for i in doc["groups"][k]["ids"]]
    files=signature([*FILES,D/"summary.json",BOOK/"freeze.json",OUT/"size-limits.json"])
    stamp=digest(json.dumps(files,sort_keys=True).encode("utf8"))
    return doc,use,primary,ids,files,stamp


def main():
    doc,use,primary,ids,files,stamp=setup()
    settings(SEEDS[0])
    fs=dev_fields()
    sims=list(sim_set("tune"))
    order=sorted(ids)
    random.Random(456711).shuffle(order)
    assert set(primary.values())<=set(order)
    print("development",len(use),"groups",len(order),"runs. Pair tests",primary,flush=True)
    info={}
    for i,ident in enumerate(order):
        r=doc["runs"][ident]
        assert r["epoch"]==32
        sim=sims if r["arch"] in CORE and r["mode"] in SIM and r["pct"]==100 else None
        out=run_one(Path(r["folder"]),F/ident,fs,stamp,eight=ident in primary.values(),simulation=sim,sim_full=True)
        assert out["model"]==r["sha256"]
        info[ident]=dict(scores={k:v["macro"] for k,v in out["results"].items()},
                         sim=out["sim"]["summary"]["scores"] if sim else None,
                         speed=out["speed"],memory=out["peak_mib"],events=out["history"])
        print(i+1,ident,"dev",round(info[ident]["scores"]["primary"]["f1"],5),
              "sim",round(info[ident]["sim"]["final_f1"],5) if sim else "-",flush=True)
    groups={}
    for k in use:
        g=doc["groups"][k]
        runs=[info[i] for i in g["ids"]]
        block={q:summary_macro([x["scores"][q] for x in runs]) for q in ("primary","raw")}
        if all(x["sim"] is not None for x in runs):
            attrs=("final_f1","final_weak_recall","instance_f1_50","count_error","size_error","tiny","pq")
            table={a:[r["sim"][a] for r in runs if r["sim"][a] is not None] for a in attrs}
            block["sim"]={a:dict(n=len(t),mean=fmean(t) if t else None,sd=stdev(t) if len(t)>1 else None) for a,t in table.items()}
        groups[k]=block
    for k,v in groups.items():
        g=doc["groups"][k]
        baseline_key=f"{g['arch']}-supervised-p{g['pct']}-d{g['draw']}"
        v["eligible"]=allowed(v["primary"]["mean"],groups[baseline_key]["primary"]["mean"])
    put(F/"summary.json",dict(inputs=files,token=stamp,groups=groups,runs=info,primary=primary))
    anchor=baseline(fs,stamp)
    candidates={}
    for arch,ident in primary.items():
        paired=pair_variants(fs,F/ident,F/"anchor",F/"pairs"/ident,stamp)
        for key,val in paired["rows"].items():
            q=val["macro"]
            base=anchor["macro"]
            ok=allowed(q,base) and q["f1"]>=base["f1"] and q["weak_recall"]>=base["weak_recall"]
            candidates[ident+"--"+key]=dict(id=ident,arch=arch,version=key,eligible=bool(ok),
                                          score=q,weight=FUSIONS[key][0],n=FUSIONS[key][1],time=val["median"])
    ranking=sorted(candidates,key=lambda k:(not candidates[k]["eligible"],-candidates[k]["score"]["quality"],
                              -candidates[k]["score"]["precision"],candidates[k]["time"],k))
    best=candidates[ranking[0]]
    put(F/"recommendation.json",dict(time=now(),inputs=files,anchor=anchor["macro"],anchor_seconds=anchor["median"],
         options=candidates,ranking=ranking,selected=ranking[0] if best["eligible"] else "cu33",challenger=ranking[0]))
    print("transfer",ranking[0],best,flush=True)


if __name__=="__main__":main()
