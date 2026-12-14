"""Common replay for full development fields and, only after candidate lock, regression fields."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parent))
from predict import *
from v35.encoders import build35
from bench import score_sim,aggregate_sim
from domain import edges
from score import allowed
from collections import defaultdict
from statistics import fmean,stdev
from r3_pair import segment

FEATURES=("f1","precision","recall","weak_recall","unique","quality")
FUSIONS={"pair":(1.,1),"mix25":(.25,1),"mix50":(.5,1),"mix25d4":(.25,8)}


def summary_macro(rows):
    return dict(mean={k:float(fmean(v[k] for v in rows)) for k in FEATURES},
        sd={k:float(stdev(v[k] for v in rows)) if len(rows)>1 else None for k in FEATURES})


def measure(m,field,cut,n,events,op=batches):
    start=perf_counter()
    p,sd=views(m,field["raw"],n=n,events=events,op=op)
    forward=perf_counter()-start
    t=perf_counter()
    y=calibrated(p[0],field["roi"],cut)
    post=perf_counter()-t
    return p[0],sd[0] if sd is not None else None,y,dict(forward=forward,post=post,total=forward+post)


def composite(anchor,proposal,weight):
    if weight==1:return proposal
    if anchor is None or anchor.shape!=proposal.shape or not 0<weight<1:raise ValueError("Expected a matching prior")
    return np.clip((1-weight)*anchor+weight*proposal,0,1).astype("f")


def calibrated_pair(p,f):
    if not np.isfinite(p).all():raise ValueError("Input scores")
    return segment(p,f["raw"],f["roi"])


def source33(device):
    from evaluate_cu33 import FINAL
    from grain_annotation import trained_model
    expected=get(BOOK/"freeze.json")["inputs"][FINAL.as_posix()]
    assert sha(FINAL)==expected
    m,_=trained_model(FINAL,device,fingerprint=True)
    assert m.starting_checkpoint_sha256==expected and getattr(m.grain_links,"cu_merge",None) is None
    return m


def route33(m,f):
    from grain_cu import spatial_profile,detail_supported
    return detail_supported(m.grain_links.cu_profile,spatial_profile(f["raw"],f["roi"]))


def prob33(m,f,ds=None):
    from grain_contours import contours
    from grain_annotation import boundary_scores
    if ds is None:ds=boundary_scores(m,f["contrast"])
    cn=contours(m.grain_links.cu_contour,f["raw"])
    return np.clip(.55*ds+.45*cn,0.,1.)


def run_one(folder,dest,fields,token,full=False,eight=False,simulation=None,sim_full=False,device="cuda"):
    target=dest/"summary.json"
    inp=get(folder/"run.json")
    if target.is_file():
        info=get(target)
        if token!=info["token"] or inp["sha256"]!=info["model"]:raise ValueError("Results and source differ")
        checked(info["files"])
        return info
    if full and not (HERE/"v37/freeze.json").exists():
        raise ValueError("Do not replay the final benchmark before freeze")
    cfg=inp["cfg"]
    assert inp["epoch"]==32 and inp["dev"]["cut"] is not None
    settings(cfg["seed"])
    gc.collect()
    torch.cuda.empty_cache()
    events=[]
    start=perf_counter()
    m,cut=load_model(folder,device,build35)
    sync(device)
    load_s=perf_counter()-start
    torch.cuda.reset_peak_memory_stats() if device=="cuda" else None
    timing={}
    outputs=defaultdict(list)
    files=[]
    start=now()
    for f in fields:
        stamp=map_identity(f["raw"],token,model=inp["sha256"],d4=eight,cut=cut)
        key=f["key"]
        path=dest/(key+".npz")
        files.append(path)
        if path.exists():
            saved=read_npz(path,stamp)
            ms=json.loads(str(saved["speed"]))
            p,y=saved["prob"],saved["labels"]
            if eight:many=saved["tta"]
        else:
            p,_,y,ms=measure(m,f,cut,1,events)
            aux={}
            if eight:
                t=perf_counter()
                ensemble,sd=views(m,f["raw"],n=8,events=events,first=p[None])
                many=ensemble[0]
                ms["extra7"]=perf_counter()-t
                aux.update(tta=many,sd=sd[0])
            write_npz(path,key=stamp,prob=p,labels=y,speed=json.dumps(ms),**aux)
        if (y[~f["roi"]]>0).any():raise ValueError("Output outside ROI")
        timing[key]=ms
        outputs["primary"].append(evaluate_map(f,edges(y),full))
        outputs["raw"].append(evaluate_map(f,raw_map(p,f["roi"]),False))
        if eight:
            plus=calibrated(many,f["roi"],cut)
            outputs["d4"].append(evaluate_map(f,edges(plus),full))
    extra=None
    if simulation is not None:
        rows=[]
        for i,r in enumerate(simulation):
            file=dest/"synth"/(r["id"]+".npz")
            files.append(file)
            stamp=map_identity(r["raw"],token,model=inp["sha256"],cut=cut)
            if file.exists():
                z=read_npz(file,stamp)
                y=z["labels"]
                speed=json.loads(str(z["speed"]))
            else:
                p,_,y,speed=measure(m,r,cut,1,events)
                write_npz(file,key=stamp,labels=y,speed=json.dumps(speed))
            row=score_sim(r,y,detail=sim_full)
            row["trace"]=dict(route="watershed",seconds=speed["total"])
            rows.append(row)
        extra=dict(rows=rows,summary=aggregate_sim(rows))
    result=dict(token=token,id=folder.name,model=inp["sha256"],device=device,cut=cut,started=start,finished=now(),
        load_s=load_s,peak_mib=torch.cuda.max_memory_allocated()/2**20 if device=="cuda" else None,
        rss_mib=process_memory(),history=events,speed=timing,files=signature(files),
        results={k:aggregate(rows) for k,rows in outputs.items()},sim=extra)
    put(target,result)
    del m
    torch.cuda.empty_cache()
    return result


def pair_variants(rows,sources,anchor,dest,token):
    path=dest/"paired.json"
    if path.exists():
        info=get(path)
        if info["token"]!=token:raise RuntimeError("Different blend recipe")
        checked(info["files"])
        return info
    scores=defaultdict(list)
    elapsed=defaultdict(list)
    files=[]
    for f in rows:
        key=f["key"]
        with np.load(sources/(key+".npz")) as z:
            normal=z["prob"]
            many=z["tta"]
            main=json.loads(str(z["speed"]))
        with np.load(anchor/(key+".npz")) as z:
            base=z["p"]
            pre=float(z["seconds"])
        for variant,(weight,n) in FUSIONS.items():
            local=normal if n==1 else many
            blob=dest/variant/(key+".npz")
            files.append(blob)
            stamp=map_identity(local,token,prior=digest(base.tobytes()),weight=weight,d4=n)
            if blob.exists():
                v=read_npz(blob,stamp)
                y=v["labels"]
                post=float(v["post"])
            else:
                t=perf_counter()
                p=composite(base,local,weight)
                y=calibrated_pair(p,f)
                post=perf_counter()-t
                write_npz(blob,key=stamp,labels=y,post=post)
            seconds=post+main["forward"]+(main["extra7"] if n>1 else 0)+(pre if weight<1 else 0)
            scores[variant].append(evaluate_map(f,edges(y),full=True))
            elapsed[variant].append(seconds)
        print("paired",sources.name,key,flush=True)
    info=dict(token=token,files=signature(files),
              rows={k:dict(**aggregate(v),seconds=elapsed[k],median=float(np.median(elapsed[k]))) for k,v in scores.items()})
    put(path,info)
    return info
