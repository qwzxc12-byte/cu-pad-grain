"""Complete in-sample-development replays on previously registered simulated fields only."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v36.separate import *
from bench import sim_set,compare_sim
from predict import write_npz,read_npz,map_identity
from v36.train import key
from audit_runs import close,save_csv
from collections import defaultdict
from itertools import product
from statistics import stdev
import gc

DEV=BASE/"dev"
ANCHOR=OUT/"history/contacts/linksB.json"
MAIN=("D-B2","E-B2","G-B2","W-B2","T-B2","T-protect")
SUPP=("G-blend","T-blend")
CORE_METRICS=("final_f1","final_weak_recall","unique_f1","instance_f1_50","pq","tiny","count_error","size_error",
       "merge_excess","split_excess","weak_merge","tiny_neighbor_merge","wasserstein_nm","err_d10_nm","err_d90_nm","ari","vi")
TOL={"final_f1":(.005,1),"tiny":(.01,1),"merge_excess":(.005,-1),"split_excess":(.005,-1),
       "count_error":(.01,-1),"size_error":(.01,-1)}


def paths():
    return [HERE/("v36/"+n+".py")for n in ("multi","targets","train","separate","development")]+[
        HERE/(n+".py")for n in ("common","bench","predict","learn","metrology","size_scores","tiny","score","domain")]+[
        TOOLS/(n+".py")for n in ("grain_links","grain_nn","cu_affinity","audit_grain_contacts")]+[HERE/"v36/plan.md",
        ANCHOR,OUT/"size-limits.json",BASE/"train.json",BASE/"design.json",S33/"synth-fit/linksB/parameters.json"]


def orig(case):
    return np.load(S33/"synth/linksB"/(case["id"]+".npy"),allow_pickle=False)


def job(ident,tag,seed,root,run,suite,choices,token,labels,anchor,device,store_prob=False):
    if suite!="tune":
        freeze=get(HERE/"v37/freeze.json")
        assert token==sha(HERE/"v37/freeze.json") and freeze["inputs"][(run/"model.pt").as_posix()]==sha(run/"model.pt")
    assert all(q in options(tag,seed)for q in choices)
    rec=get(run/"run.json")
    assert rec["cfg"]["id"]==ident and rec["cfg"]["arch"]==tag and rec["cfg"]["seed"]==seed
    info=dict(token=token,id=ident,model=rec["sha256"],tag=tag,seed=seed,methods=list(choices),suite=suite,
              sha=sha(run/"run.json"),device=device,store_prob=store_prob)
    dest=root/"summary.json"
    if dest.is_file():
        obj=get(dest)
        if obj["spec"]!=info:raise ValueError("Stale conditions")
        checked(obj["files"])
        return obj
    started=now()
    t=perf_counter()
    model=decode_model(run,device)
    if device=="cuda":
        torch.cuda.synchronize()
        torch.cuda.reset_peak_memory_stats()
    load_s=perf_counter()-t
    results=defaultdict(list)
    elapsed=defaultdict(list)
    ranges=[]
    files=[]
    for r in labels:
        stamp=map_identity(r["raw"],token,spec=info,roi=digest(r["roi"].tobytes()))
        path=root/(r["id"]+".npz")
        full=root/(r["id"]+".json")
        files.extend([path,full])
        if full.exists():
            record=get(full)
            if record["input"]!=stamp or sha(path)!=record["sha256"]:raise ValueError("Stale field")
        else:
            t=perf_counter()
            q=probability(model,r["raw"])
            speed=dict(forward=perf_counter()-t)
            pack=dict(wall_probability=q[8])
            if 11 in HEADS[tag]:pack["error_probability"]=q[11]
            if tag=="T":pack["tiny_probability"]=q[12]
            if tag in LINK and store_prob:pack["links"]=q[:8]
            extra=anchor(r) if "blend" in choices else None
            for c in choices:
                t=perf_counter()
                y=segment(q,r["roi"],c,extra)
                speed[c]=perf_counter()-t
                pack[c]=y
            risk_data=assess_error(q,tag,r)
            write_npz(path,key=stamp,**pack)
            row={c:measure_label(r,pack[c])for c in choices}
            record=dict(input=stamp,sha256=sha(path),risk=risk_data,metrics=row,speed=speed)
            put(full,record)
        for c in choices:
            z=record["metrics"][c]
            assert z["id"]==r["id"]
            results[c].append(z)
            elapsed[c].append(record["speed"]["forward"]+record["speed"][c])
        ranges.append(record["risk"])
    groups={c:statistics_for(rows)for c,rows in results.items()}
    result=dict(spec=info,started=started,finished=now(),load_s=load_s,risk=risk_summary(ranges),summaries=groups,files=signature(files),
        elapsed=dict(elapsed),gpu_mib=torch.cuda.max_memory_allocated()/2**20 if device=="cuda"else None,
        process_mib=process_memory())
    put(dest,result)
    del model
    gc.collect()
    if device=="cuda":torch.cuda.empty_cache()
    print(suite,ident,{k:(round(v["scores"]["instance_f1_50"],4),round(v["scores"]["count_error"],4))for k,v in groups.items()},flush=True)
    return result


def rows(root,method,expected):
    table=[get(v)["metrics"][method] for v in sorted(Path(root).glob("synthetic-*.json"))]
    assert len(table)==expected
    return table


def failures(x,ref,missing):
    bad=[k for k,(tol,sign)in TOL.items()if x[k] is None or (x[k]-ref[k])*sign < -tol]
    if missing:bad.append("missing")
    return bad


def measure_error(x):
    return (x["count_error"]+x["size_error"])/2


def decision(groups,ref):
    ref=ref["scores"]
    for k in (*MAIN,*SUPP):
        r=groups[k]
        r["violations"]=failures(r["mean"],ref,r["missing"])
        r["first_violations"]=failures(r["seeds"][0],ref,r["first_missing"])
    def rank(k):
        v=groups[k]
        x=v["mean"]
        return (len(v["violations"]),measure_error(x),-x["instance_f1_50"],-x["pq"],-x["tiny"],k)
    ordered=sorted(MAIN,key=rank)
    best=ordered[0]
    b=groups[best]
    passed=(not b["violations"] and not b["first_violations"] and
            measure_error(b["mean"])<measure_error(ref)and measure_error(b["seeds"][0])<measure_error(ref))
    return dict(order=ordered,chosen=best if passed else "cu33",challenger=best,
              change=measure_error(b["mean"])-measure_error(ref),changes_first=measure_error(b["seeds"][0])-measure_error(ref))


def refsummary(cases,root):
    prior=get(ANCHOR)
    checked(prior["inputs"])
    old=prior["rows"]["B2"]
    table=[]
    for r,s in zip(cases,old,strict=True):
        y=split_graph(r["roi"],orig(r))
        z=measure_label(r,y)
        for k,v in s.items():
            assert z[k]==v,(k,r["id"])
        path=root/"cu33"/(r["id"]+".npz")
        if not path.exists():write_npz(path,labels=y)
        else:
            with np.load(path,allow_pickle=False)as blob:assert np.array_equal(blob["labels"],y)
        table.append(z)
    s=statistics_for(table)
    assert s["scores"]==prior["summaries"]["B2"]["scores"]
    return table,s


def analysis(device="cuda"):
    check()
    document=get(BASE/"trained.json")
    assert len(document["records"])==24
    checked(get(BASE/"design.json")["inputs"])
    assert document["token"]==sha(BASE/"design.json")
    refs=[*paths(),BASE/"trained.json"]
    files=signature(refs)
    token=digest(json.dumps(files,sort_keys=True).encode())
    tune=list(sim_set("tune"))
    refs_rows,anchor=refsummary(tune,DEV)
    put(DEV/"reference.json",dict(summary=anchor,rows=refs_rows))
    print("Replayed 0.4.33 all",len(refs_rows),"development fields",flush=True)
    outputs=defaultdict(list)
    results={}
    for tag,seed in product(TAGS,SEEDS):
        ident=key(tag,seed)
        run=BASE/"jobs"/ident
        root=DEV/ident
        meta=get(run/"run.json")
        assert meta==document["records"][ident] and meta["status"]=="complete"
        assert meta["sha256"]==sha(run/"model.pt")
        report=job(ident,tag,seed,root,run,"tune",options(tag,seed),token,tune,orig,device,True)
        files.update(signature([root/"summary.json",run/"run.json"]))
        results[ident]=dict(risk=report["risk"],times=report["elapsed"])
        for mode,q in report["summaries"].items():
            support={k:q["scores"][k]for k in CORE_METRICS}
            support.update(interior=q["tiny_audit"]["interior"]["recall"],edge=q["tiny_audit"]["edge"]["recall"])
            outputs[tag+"-"+mode].append(dict(id=ident,seed=seed,scores=support,seconds=median(report["elapsed"][mode]),
                    missing=q["missing"]["size_error"]+q["missing"]["count_error"]))
    groups={}
    for name,v in outputs.items():
        tag,mode=name.split("-")
        assert [r["seed"]for r in v]==list(SEEDS[:1]if mode=="blend"else SEEDS)
        vals=[x["scores"]for x in v]
        def valid(k):return [a[k]for a in vals if a[k]is not None]
        groups[name]=dict(records=v,seeds=vals,missing=sum(x["missing"]for x in v),first_missing=v[0]["missing"],
            mean={k:mean(valid(k))if valid(k)else None for k in vals[0]},
            sd={k:stdev(valid(k))if len(valid(k))>1 else None for k in vals[0]},
            vs33=compare_sim(rows(DEV/v[0]["id"],mode,18),refs_rows))
    pick=decision(groups,anchor)
    assert len(groups)==21 and sum(len(q["records"])for q in groups.values())==59
    doc=dict(token=token,time=now(),inputs=files,groups=groups,results=results,anchor=anchor,selection=pick)
    put(DEV/"summary.json",doc)
    print("Checked",len(groups),pick,flush=True)


if __name__=="__main__":
    cv2.setNumThreads(1)
    if "--check"in sys.argv:
        check()
        print(sum(len(options(t,s))for t,s in product(TAGS,SEEDS)),"evaluations")
    else:analysis()
