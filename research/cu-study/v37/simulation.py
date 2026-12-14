"""Frozen synthetic partitions, native gate replay, matched multi-head ablations and region classifiers."""
from pathlib import Path
import sys,os
os.environ["CUBLAS_WORKSPACE_CONFIG"]=":4096:8"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37.product import *
from bench import aggregate_sim,sim_set,limits,score_sim,compare_sim
from v36.development import job,options,BASE as BASE36,key as name36,rows as arm_rows
from v36.separate import (measure_label,statistics_for,trace_tiny,compute,support_tiny,split_graph,parameters)
from v36.refit import reclassify,load_cost
from grain_links import _cores
from cu_affinity import complete
from domain import edges
from scipy.ndimage import binary_erosion
from collections import Counter
from functools import lru_cache
import traceback

SYN=D/"synthetic"
VINTAGE=("r3","cu31","cu32","cu33")
REFITS=("E","T")
LOG=SYN/"events.jsonl"


def cut_bound(r,p,mask):
    # Import after device initialization. This module's CPU command-line flag must not affect the inference device.
    prior=os.environ.get("CUDA_VISIBLE_DEVICES")
    try:
        from v36.upper import trace
    finally:
        if prior is None:os.environ.pop("CUDA_VISIBLE_DEVICES",None)
        else:os.environ["CUDA_VISIBLE_DEVICES"]=prior
    return trace(r,p,mask)[0]


def version_paths():
    return signature([HERE/p for p in ("v37/registry.py","v37/product.py","v37/simulation.py","v36/development.py","v36/separate.py",
                  "v36/upper.py","v36/refit.py","v36/multi.py","bench.py","size_scores.py","tiny.py","metrology.py")]+[D/"generated.json"])


def init():
    plan,token=locked()
    info=get(D/"generated.json")
    assert info["token"]==token
    checked(info["inputs"])
    cv2.setNumThreads(1)
    torch.set_num_threads(2)
    torch.backends.cudnn.benchmark=False
    return plan,token


def cases(suite,contrast=False):
    info=get(D/"generated.json")["sets"][suite]
    for f,t in zip(sim_set(suite,contrast),info,strict=True):
        assert f["id"]==t["id"] and digest(f["raw"].tobytes())==t["raw"]
        if all(f["case"]):assert f["case"]==t["case"]
        f["case"]=t["case"]
        yield f


def vintage_dir(suite,tag):
    assert tag in VINTAGE
    return (OLD if suite!="fresh"else SYN)/suite/tag


def vintage_map(suite,tag,ident):
    path=vintage_dir(suite,tag)/(ident+".npz")
    if suite!="fresh":verify(path)
    with np.load(path,allow_pickle=False)as z:
        return z["labels"],json.loads(str(z["trace"])),str(z["model"])


def materialize(suite,tag):
    plan,token=locked()
    dst=SYN/suite/"base"/(tag+".json")
    if dst.exists():
        done=get(dst)
        assert done["token"]==token
        checked(done["files"])
        return done
    prior=None
    folder=vintage_dir(suite,tag)
    expected=verify(MODELS[tag])
    if suite!="fresh":
        history=OUT/"history/synthetic"/suite/(tag+".json")
        verify(history)
        prior=get(history)
    else:
        model=open_legacy(tag,"cuda")
        folder.mkdir(parents=True,exist_ok=True)
    rows=[]
    started=now()
    files=[]
    for i,r in enumerate(cases(suite,contrast=suite=="fresh")):
        name=r["id"]
        path=folder/(name+".npz")
        if not path.exists():
            if prior is not None:raise ValueError("Missing frozen baseline")
            y,ds,tr=infer(model,r["raw"],r["contrast"],r["roi"])
            write_npz(path,labels=y,ds=ds,trace=json.dumps(tr),model=expected,lock=token)
        y,tr,h=vintage_map(suite,tag,name)
        assert h==expected and y.shape==r["raw"].shape
        if suite=="fresh":
            with np.load(path,allow_pickle=False)as z:assert str(z["lock"])==token
        files.append(path)
        z=score_sim(r,y)
        z["trace"]=tr
        if prior:
            old=prior["rows"][i]
            for k in ("id","die","metrics","info","trace","contacts"):
                assert old[k]==z[k],(suite,tag,name,k)
        z["tiny"]=trace_tiny(r,y,limits(),z["info"])
        z["bins"]=compute(r,y,limits(),z["info"])
        rows.append(z)
        if (i+1)%27==0:print("baseline",suite,tag,i+1,now(),flush=True)
    stats=statistics_for(rows)
    if prior:assert stats["scores"]==prior["summary"]["scores"]
    report=dict(token=token,suite=suite,tag=tag,weight=expected,files=signature(files),rows=rows,summary=stats,started=started,finished=now(),
                routes=dict(Counter(v["trace"]["route"] for v in rows)))
    put(dst,report)
    print(suite,tag,report["routes"],round(stats["scores"]["final_f1"],6),flush=True)
    if suite=="fresh":
        del model
        gc.collect()
        torch.cuda.empty_cache()
    return report


def anchor(suite,case):
    path=SYN/suite/"anchor"/(case["id"]+".npz")
    with np.load(path,allow_pickle=False)as z:return z["links"]


def make_anchor(suite):
    status=SYN/suite/"anchor/summary.json"
    token=sha(LOCK)
    if status.exists():
        q=get(status);assert q["token"]==token
        checked(q["files"])
        return q
    model=open_legacy("cu33","cuda")
    hybrid=None
    saved,rows,audit,events=[],[],[],[]
    for i,r in enumerate(cases(suite,True)):
        ident=r["id"]
        p=status.parent/(ident+".npz")
        y,t,sha0=vintage_map(suite,"cu33",ident)
        assert sha0==model.starting_checkpoint_sha256
        route,gate=active(model,r)
        assert t["route"]==route
        if p.is_file():
            memo=read_npz(p,token)
            links=memo["links"]
            candidate=memo["labels"]
        else:
            links=link_scores(model.grain_links,r["raw"])
            if route=="cu_affinities":
                candidate=y.copy()
            else:
                if hybrid is None:hybrid,_=open_single("V","cuda")
                candidate,test=standalone(model,hybrid,r,events)
                assert test["route"]==route
            write_npz(p,key=token,links=links,labels=candidate)
        saved.append(p)
        again=split_graph(r["roi"],links)
        edge_diff=int(np.sum((edges(again)^edges(y))&r["valid"]))if route=="cu_affinities"else None
        rng_diff=int(np.sum(again!=y))if route=="cu_affinities"else None
        if route=="cu_affinities":
            assert np.array_equal(y,candidate)
            block=cut_bound(r,links,again)
        else:block=None
        audit.append(dict(id=ident,route=route,gate=gate,id_diff=rng_diff,valid_edge_diff=edge_diff,trace=block))
        z=measure_label(r,candidate)
        rows.append(z)
        if (i+1)%27==0:print("anchor",suite,i+1,flush=True)
    result=dict(token=token,files=signature(saved),audit=audit,summary=statistics_for(rows),rows=rows,events=events,
            routes=dict(Counter(a["route"]for a in audit)),ended=now())
    print("V-add",suite,result["routes"],sum(bool(a["valid_edge_diff"])for a in audit),flush=True)
    put(status,result)
    del hybrid,model
    gc.collect()
    torch.cuda.empty_cache()
    return result


def research(suite,doc,token):
    root=SYN/suite/"arms"
    measurements=list(cases(suite))
    paths=[]
    for name,rec in doc["synthetic"].items():
        tag=name.split("-")[1]
        s=rec["seed"]
        assert name36(tag,s)==name
        home=Path(rec["path"])
        assert verify(home/"model.pt")==rec["sha"]
        verify(home/"run.json")
        modes=options(tag,s)if s==FIRST else ["protect"]
        obj=job(name,tag,s,root/name,home,suite,modes,token,measurements,lambda r:anchor(suite,r),"cuda",tag in REFITS and s==FIRST)
        assert obj["spec"]["model"]==rec["sha"]and obj["spec"]["suite"]==suite
        paths.append(root/name/"summary.json")
    return paths


def adapted(suite):
    base=SYN/suite
    out=base/"adapted.json"
    if out.exists():
        verified=get(out)
        checked(verified["files"])
        return verified
    files=[]
    reps={}
    for tag in REFITS:
        ident=name36(tag,FIRST)
        folder=base/"arms"/ident
        param=V36/"refit"/ident/"parameters.json"
        verify(param)
        params=load_cost(get(param))
        records=[]
        trace=[]
        for r in cases(suite):
            path=folder/(r["id"]+".npz")
            with np.load(path,allow_pickle=False)as z:
                links=z["links"]
                normal=split_graph(r["roi"],links)
                assert np.array_equal(z["B2"],normal)
                if tag=="T":
                    p=support_tiny(links,z["tiny_probability"])
                    trace.append(dict(id=r["id"],trace=cut_bound(r,p,z["protect"])))
            y=reclassify(r["roi"],links,params)
            dest=base/"adapted"/tag/path.name
            write_npz(dest,labels=y)
            files.append(dest)
            records.append(measure_label(r,y))
        reps[tag]=dict(rows=records,summary=statistics_for(records),trace=trace)
        print("refit",tag,suite,round(reps[tag]["summary"]["scores"]["final_f1"],6),flush=True)
    result=dict(files=signature(files),token=sha(LOCK),results=reps)
    put(out,result)
    return result


def main():
    plan,token=init()
    is_history="--history"in sys.argv
    marker=SYN/("history.json"if is_history else "complete.json")
    if marker.exists():
        d=get(marker)
        assert token==d["token"]
        checked(d["outputs"])
        print("Already checked",marker)
        return
    if is_history:
        assert not torch.cuda.is_available()
        groups=SETS[:2]
    else:
        old=get(SYN/"history.json")
        assert old["token"]==token
        checked(old["outputs"])
        groups=SETS
    log(LOG,dict(event="start",history=is_history,at=now(),token=token))
    paths=[]
    if is_history:
        for suite in groups:
            for tag in VINTAGE:
                materialize(suite,tag)
                paths.append(SYN/suite/"base"/(tag+".json"))
    else:
        for tag in ("cu33","r3","cu32","cu31"):
            materialize("fresh",tag)
            paths.append(SYN/"fresh/base"/(tag+".json"))
        for suite in groups:
            make_anchor(suite)
            paths.append(SYN/suite/"anchor/summary.json")
        config()
        for suite in groups:
            paths+=research(suite,plan,token)
            adapted(suite)
            paths.append(SYN/suite/"adapted.json")
    put(marker,dict(inputs=version_paths(),outputs=signature(paths),token=token,ended=now()))
    log(LOG,dict(event="complete",history=is_history,at=now(),token=token))
    print("Completed",marker,flush=True)


if __name__=="__main__":
    try:main()
    except Exception:
        log(LOG,dict(at=now(),event="error",trace=traceback.format_exc()[-2200:]))
        raise
