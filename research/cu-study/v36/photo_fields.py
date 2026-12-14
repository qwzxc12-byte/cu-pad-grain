"""Development comparisons using the 0.4.35 photo anchor. Reusable locked evaluation functions."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v36.photo import *
from score import allowed,aggregate
from fieldwork import composite,calibrated_pair,summary_macro
from predict import map_identity,read_npz,write_npz,dev_fields,evaluate_map,sync,calibrated,tiled
from domain import edges
from statistics import median
from itertools import product
from collections import defaultdict
import gc

FOLDER=REAL/"fields"
SOURCE=OUT/"v35/fields/anchor"
BASELINE=SOURCE/"base.json"
STD=("primary","common")
OPTIONS=("pair","mix","add","soft")
DIRECTIONS={"pair":"R3 병합","mix":"평균","add":"약한 곳 보강","soft":"약한 선 가중"}


def configurations(mode):
    if mode=="A":return [*STD,"mix"]
    if mode not in EXTRA:return list(STD)
    return [*STD,"pair","mix","add"]+(["soft"]if mode=="V"else [])


def candidate_probability(anchor,proposal,weak,variant):
    if variant=="pair":return proposal
    if variant=="mix":return composite(anchor,proposal,.25)
    if variant not in ("add","soft"):raise KeyError(variant)
    if anchor is None or anchor.shape!=proposal.shape:raise ValueError("Anchor required")
    if variant=="soft"and (weak is None or weak.shape!=proposal.shape):raise ValueError("Missing predicted weak cue")
    coef=weak if variant=="soft" else 1.
    return (anchor+.25*coef*np.maximum(proposal-anchor,0)).clip(0.,1.).astype("f")


def segment_photo(f,prob,cut,variant,anchor=None,weak=None):
    if variant in STD:return calibrated(prob,f["roi"],cut if variant=="primary"else .30)
    p=candidate_probability(anchor,prob,weak,variant)
    return calibrated_pair(p,f)


def forward(model,f,mode,events):
    t=perf_counter()
    ps=tiled(model,f["raw"],events=events)
    assert ps.shape==(9,*f["raw"].shape)
    pred=dict(prob=ps[0])
    if mode in ("G","V"):pred["error"]=ps[7]
    if mode=="V":pred["weak"]=ps[8]
    return pred,perf_counter()-t


def anchor35(f):
    with np.load(SOURCE/(f["key"]+".npz"),allow_pickle=False)as a:return a["p"],float(a["seconds"])


def run_job(mode,seed,cases,choices,directory,token,device="cuda",suite="tune",anchor=anchor35):
    assert all(k in configurations(mode)for k in choices)
    ident=key(mode,seed)
    home=REAL/"jobs"/ident
    if suite!="tune":
        freeze=get(HERE/"v37/freeze.json")
        assert sha(HERE/"v37/freeze.json")==token and freeze["inputs"][(home/"model.pt").as_posix()]==sha(home/"model.pt")
    rec=get(home/"run.json")
    assert rec["cfg"]["mode"]==mode and rec["cfg"]["seed"]==seed and rec["epoch"]==32
    spec=dict(mode=mode,seed=seed,token=token,choices=list(choices),device=device,model=rec["sha256"],suite=suite)
    status=directory/"summary.json"
    if status.exists():
        report=get(status)
        assert report["spec"]==spec
        checked(report["files"])
        return report
    started=now()
    t=perf_counter()
    model,cut=load_model(home,device)
    sync(device)
    if device=="cuda":torch.cuda.reset_peak_memory_stats()
    duration=perf_counter()-t
    files=[]
    groups=defaultdict(list)
    elapsed=defaultdict(list)
    events=[]
    for f in cases:
        dest=directory/(f["key"]+".npz")
        files.append(dest)
        identity=map_identity(f["raw"],token,**spec_without_token(spec),roi=digest(f["roi"].tobytes()))
        if dest.exists():
            data=read_npz(dest,identity)
            speeds=json.loads(str(data["speed"]))
        else:
            data,sec=forward(model,f,mode,events)
            use_anchor=any(q in ("mix","soft","add")for q in choices)
            base,prior=anchor(f) if use_anchor else (None,0.)
            speeds=dict(forward=sec,anchor=prior)
            for c in choices:
                t=perf_counter()
                data[c]=segment_photo(f,data["prob"],cut,c,base,data.get("weak"))
                speeds[c]=perf_counter()-t
            write_npz(dest,key=identity,**data,speed=json.dumps(speeds))
        if set(STD)<=set(choices) and cut==.30:assert np.array_equal(data["primary"],data["common"])
        for c in choices:
            labels=data[c]
            assert labels.shape==f["raw"].shape and not labels[~f["roi"]].any()
            groups[c].append(evaluate_map(f,edges(labels),True))
            sec=speeds["forward"]+speeds[c]+(speeds["anchor"]if c in ("mix","soft","add")else 0.)
            elapsed[c].append(sec)
    report=dict(started=started,ended=now(),spec=spec,cut=cut,files=signature(files),load=duration,
         process_mib=process_memory(),gpu_mib=torch.cuda.max_memory_allocated()/2**20 if device=="cuda"else None,
         events=events,results={c:dict(**aggregate(v),times=elapsed[c],median=median(elapsed[c]))for c,v in groups.items()})
    put(status,report)
    del model
    gc.collect()
    if device=="cuda":torch.cuda.empty_cache()
    print(ident,suite,{c:round(v["macro"]["f1"],4)for c,v in report["results"].items()},flush=True)
    return report


def spec_without_token(spec):return {k:v for k,v in spec.items()if k!="token"}


def decide(groups,base):
    def ok(v):
        return allowed(v,base)and v["weak_recall"]>=base["weak_recall"]and v["f1"]>=base["f1"]
    candidates=[]
    for name,r in groups.items():
        if r["variant"]not in OPTIONS:continue
        p=r["mean"]
        item=dict(label=name,mean_ok=ok(p),first_ok=ok(r["seeds"][0]),quality=p["quality"],precision=p["precision"],
                  seconds=median(r["speed"]))
        item["eligible"]=item["mean_ok"]and item["first_ok"]
        candidates.append(item)
    assert len(candidates)==11
    order=sorted(candidates,key=lambda v:(not v["eligible"],-v["quality"],-v["precision"],v["seconds"],v["label"]))
    first=order[0]
    return dict(selected=first["label"]if first["eligible"] else "cu33",challenger=first["label"],rank=order)


def dependencies():
    return [HERE/x for x in ("v36/photo-plan.md","v36/photo_fields.py","v36/photo.py","predict.py","score.py",
            "fieldwork.py","domain.py")]+[BASELINE,REAL/"trained.json",REAL/"design.json"]+list((TOOLS/"r3_pair").glob("*.py"))+[
            TOOLS/"r3_pair/pair-lr-ds-fold0.json"]


def main():
    master=get(REAL/"trained.json")
    assert master["token"]==sha(REAL/"design.json") and len(master["runs"])==21
    checked(get(REAL/"design.json")["inputs"])
    b=get(BASELINE)
    checked(b["files"])
    ref=b["evaluation"]["macro"]
    files=signature(dependencies())
    token=digest(json.dumps(files,sort_keys=True).encode())
    cases=dev_fields()
    recs={}
    for m,s in product(MODES,SEEDS):
        k=key(m,s)
        root=FOLDER/k
        recs[k]=run_job(m,s,cases,configurations(m),root,token)
        assert recs[k]["spec"]["model"]==master["runs"][k]["sha256"]
        files.update(signature([root/"summary.json"]))
    groups={}
    for m in MODES:
        for variant in configurations(m):
            rr=[recs[key(m,s)]["results"][variant]for s in SEEDS]
            values=[r["macro"]for r in rr]
            groups[m+"-"+variant]=dict(mode=m,variant=variant,speed=[v["median"]for v in rr],seeds=values,
                  **summary_macro(values))
    selection=decide(groups,ref)
    assert len(groups)==25
    put(FOLDER/"summary.json",dict(token=token,inputs=files,groups=groups,anchor=ref,selection=selection,at=now()))
    print("Replayed 75 conditions.",selection["selected"],selection["challenger"],flush=True)


def check():
    count=0
    base=np.array([[.6,.1,.5]],"f")
    prob=np.array([[.3,.9,.5]],"f")
    weak=np.array([[.2,.5,.8]],"f")
    ref=dict(precision=.8,unique=.8,weak_recall=.6,f1=.9,quality=.8)
    groups={}
    for m in MODES:
        for op in configurations(m):
            count+=1
            if op not in OPTIONS:continue
            v=candidate_probability(base,prob,weak,op)
            expected={"pair":[.3,.9,.5],"mix":[.525,.3,.5],"add":[.6,.3,.5],"soft":[.6,.2,.5]}
            assert np.allclose(v[0],expected[op])
            groups[m+"-"+op]=dict(variant=op,speed=[1.,1.,1.],mean=dict(ref),seeds=[dict(ref)]*3)
    assert count==25
    for row in groups.values():row["seeds"][0]["weak_recall"]-=.00001
    assert decide(groups,ref)["selected"]=="cu33"
    groups["V-soft"]["seeds"][0]=dict(ref)
    assert decide(groups,ref)["selected"]=="V-soft"
    print("25 real conditions, 11 R3 candidates and no weak-recall exception verified")


if __name__=="__main__":
    check()
    if "--check" not in sys.argv:main()
