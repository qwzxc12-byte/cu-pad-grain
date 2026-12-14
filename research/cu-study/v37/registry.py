"""The only product policy and candidate register. Final data cannot be read by a runner before lock."""
from pathlib import Path
import sys,os
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from common import *
import numpy as np

D=OUT/"v37"
LOCK=HERE/"v37/freeze.json"
V34=OUT/"v34"
V35=OUT/"v35"
V36=OUT/"v36"
OLD_TAGS=("r3","cu31","cu32","photo","cu33")
CANDIDATE="v36"
AUX="v35"
SETTINGS=("nominal","contrast","bright","slope","noise","blur","resample")
TREATMENTS=("cu33",CANDIDATE,"ds","segformer","hybrid")
METHODS=("r3","cu32","cu33","ds","resnet","segformer","hybrid","ssl","pseudo","v35","V","v36")
SETS=("original","second","fresh")
FIRST=SEEDS[0]
CHA="V-add"
SIM="T-protect"
FUS="hybrid-pseudo-p100-d1-s20261214--mix25"
SINGLE={**{k:[34,f"{k}-r{1 if k=='resnet' else 0}-s{FIRST}"]for k in ("ds","resnet","hybrid","segformer")},
        "ssl":[35,f"ds-ssl-p100-d1-s{FIRST}"],"pseudo":[35,f"hybrid-pseudo-p100-d1-s{FIRST}"],
        "V":[36,f"photo-V-s{FIRST}"]}
AGG=(.01,.02,.01)
FORMULA=dict(real="visible + 0.25 * max(hybrid - visible, 0), unchanged links",comparison="0.75 * visible + 0.25 * pseudo",
        synthetic="unchanged cu33 native gate and B2",point="center",min_f1=.01,precision=.02,unique=.01,
        min_weak=0.,max_synthetic_f1=.005,max_new_topology=.005,count_and_size=.01,tiny=.01,runtime=1.5)


def root(stage):
    return {34:V34,35:V35/"jobs",36:V36/"real/jobs",0:V36/"jobs"}[stage]


def locked():
    if not LOCK.is_file():raise RuntimeError("Freeze before any evaluation")
    p=get(LOCK)
    assert p["photo"]==CHA and p["sim"]==SIM and p["seed"]==list(SEEDS) and p["primary"]==CANDIDATE
    assert p["single"]==SINGLE and p["rules"]==FORMULA and p["supplement"]==list(METHODS)
    assert sha(Path(__file__).resolve())==p["inputs"]["research/cu-study/v37/registry.py"]
    assert sha(HERE/"v37/plan.md")==p["inputs"]["research/cu-study/v37/plan.md"]
    return p,sha(LOCK)


def verify(path):
    p,_=locked()
    local=Path(path)
    if local.is_absolute():local=local.relative_to(ROOT)
    expected=p["inputs"][local.as_posix()]
    if sha(local)!=expected:raise ValueError("Unregistered change "+str(local))
    return expected


def apply_change(x,kind,j):
    import cv2
    if kind=="nominal":return x.copy()
    if kind=="contrast":a=(x.astype("f")-128)*.55+128.
    elif kind=="bright":a=x.astype("f")+30.
    elif kind=="slope":a=x+np.linspace(-35.,35.,x.shape[1])[None]
    elif kind=="noise":a=x+np.random.default_rng([370041,j,37]).normal(0.,8.,x.shape)
    elif kind=="blur":a=cv2.GaussianBlur(x,(11,11),1.35)
    elif kind=="resample":
        h,w=x.shape
        a=cv2.resize(cv2.resize(x,(max(1,w//2),max(1,h//2)),interpolation=cv2.INTER_AREA),(w,h),interpolation=cv2.INTER_LINEAR)
    else:raise KeyError(kind)
    return np.clip(np.rint(a),0,255).astype("u1")


def refined(base,q,variant):
    if base.shape!=q.shape or not (np.isfinite(base).all() and np.isfinite(q).all()):raise ValueError("Misaligned evidence")
    if variant=="v35":return np.clip(.75*base+.25*q,0,1).astype("f")
    if variant=="v36":return np.clip(base+.25*np.maximum(q-base,0),0,1).astype("f")
    raise ValueError(variant)


def freeze():
    if LOCK.exists():raise FileExistsError("Already frozen")
    if (D/"fresh").exists()or (D/"regression").exists():raise RuntimeError("Unexpected pre-lock test state")
    source=[HERE/p for p in ("PROTOCOL.md","v34/plan.md","v35/plan.md","v35/field-plan.md","v35/unlabeled-plan.md",
        "v36/plan.md","v36/photo-plan.md","v36/refit-plan.md","v36/tiny-path.md","v37/plan.md","blind/plan.md","paired/README.md",
        "heldout.json","common.py","predict.py","score.py","models.py","learn.py","fieldwork.py","history.py",
        "bench.py","domain.py","tiny.py","size_scores.py","diagnose_size.py","metrology.py","v35/encoders.py",
        "v35/unlabeled.py","v36/multi.py","v36/photo.py","v36/photo_fields.py","v36/development.py","v36/targets.py",
        "v36/separate.py","v36/refit.py","v36/upper.py","v36/upsample.py","v37/registry.py")]
    older=get(BOOK/"freeze.json")
    protected=get(DATA/"manifest.json")["protected"]
    source+=[Path(k)for k in (*older["inputs"],*protected)]
    source+=[BOOK/"freeze.json",OLD/"summary.json",OLD/"probes/contacts.json",OUT/"history/summary.json",DATA/"index.json",
            DATA/"manifest.json",OUT/"size-limits.json",DATA/"synth.json",OUT/"hold/lock.json",OUT/"hold/package.json",
            V34/"summary.json",V34/"matched.json",V34/"fields/summary.json",V35/"unlabeled/summary.json",V35/"comparison.json",
            V35/"summary.json",V35/"fields/summary.json",V35/"fields/recommendation.json",V35/"composition/summary.json",
            V36/"trained.json",V36/"dev/summary.json",V36/"real/trained.json",V36/"real/fields/summary.json",V36/"refit/summary.json",
            V36/"refit/guard.json",S33/"synth-fit/linksB/parameters.json",TOOLS/"prepare_public_cu.py",TOOLS/"train_cu_cost.py"]
    package=get(OUT/"hold/package.json")
    for k in ["inputs","images","references"]:
        checked(package[k]);source+=[Path(f)for f in package[k]]
    checked(get(OUT/"hold/lock.json")["files"])
    prior=get(OLD/"probes/contacts.json")["results"]["cu33"]
    points=sorted({r["key"]for r in prior["rows"]})
    assert len(points)==6 and len(prior["rows"])==201
    source+=[S33/"stage"/(k+".npz")for k in points]
    source+=list((OLD/"probes").glob("*.npz"))
    for t in OLD_TAGS:
        source+=list((OLD/"test"/t).glob("*.npz"))+[OLD/"test"/t/"result.json"]
    source+=list((OUT/"history/cu33").glob("*.npz"))
    for suite in SETS[:2]:
        for m in ("r3","cu31","cu32","cu33"):
            source+=[OUT/"history/synthetic"/suite/(m+".json"),OLD/suite/m/"result.json"]
            source+=list((OLD/suite/m).glob("*.npz"))
    for tag in ("E","T"):
        source+=[V36/f"refit/links-{tag}-s{FIRST}"/"parameters.json"]
    p34=get(V34/"summary.json")
    same=get(V34/"matched.json")
    rows34=sorted({k for r in p34["rows"].values()for k in r["ids"]}|
                  {z["id"]for v in same["rows"].values()for z in v})
    p35=get(V35/"fields/summary.json")
    rows35=sorted(p35["runs"])
    p36=get(V36/"real/fields/summary.json")
    q36=get(V36/"dev/summary.json")
    choice=get(V35/"fields/recommendation.json")
    assert choice["selected"]=="cu33"and choice["challenger"]==FUS
    assert p36["selection"]["selected"]==p36["selection"]["challenger"]==CHA
    assert q36["selection"]["chosen"]=="cu33"and q36["selection"]["challenger"]==SIM
    modes=get(V35/"unlabeled/summary.json")["ranking"]
    assert modes[:2]==["watershed","intensity"]
    rows36=sorted(get(V36/"real/trained.json")["runs"])
    sim=sorted(k for k in get(V36/"trained.json")["records"]if k.endswith(str(FIRST))or k.startswith("links-T-"))
    assert [len(z)for z in (rows34,rows35,rows36,sim)]==[27,195,21,10]
    trials={}
    cases={}
    from collections import Counter
    for expr,ids in [(34,rows34),(35,rows35),(36,rows36),(0,sim)]:
        for k in ids:
            folder=root(expr)/k
            r=get(folder/"run.json")
            assert r["status"]=="complete" and r["cfg"]["seed"] in SEEDS
            rec=dict(stage=expr,seed=r["cfg"]["seed"],name=k,path=folder.as_posix(),sha=r["sha256"])
            if expr==0:
                assert r["epoch"]in (16,32)
                cases[k]=rec
            else:
                assert r["epoch"]==32 and r["dev"]["cut"] in (.18,.3,.42)
                trials[k]=dict(**rec,group=k.rsplit("-s",1)[0],cut=r["dev"]["cut"])
            source.extend([folder/"model.pt",folder/"run.json"])
    support=V35/"jobs"/f"hybrid-mask-p100-d1-s{FIRST}"
    source.extend([support/"run.json",support/"model.pt"])
    assert set(Counter(r["group"]for r in trials.values()).values())=={3}and len(trials)==243
    assert all(k in trials and trials[k]["stage"]==s for s,k in SINGLE.values())
    assert len(set(t["group"]for t in trials.values()))==81
    assert len(package["manifest"])==18 and len(package["references"])==8
    print("Checking frozen scripts, model files and inputs",len(source),flush=True)
    inputs=signature(set(source))
    for orig in (protected,older["inputs"]):
        for path,h in orig.items():assert inputs[Path(path).as_posix()]==h,path
    for r in [*trials.values(),*cases.values()]:assert inputs[r["path"]+"/model.pt"]==r["sha"]
    assert inputs[(support/"model.pt").as_posix()]==get(support/"run.json")["sha256"]
    stamp=dict(inputs=inputs,photo=CHA,primary=CANDIDATE,sim=SIM,original_synth="cu33",aux=FUS,rules=FORMULA,
             seed=list(SEEDS),regression=trials,synthetic=cases,groups=81,single=SINGLE,unsup=modes,supplement=list(METHODS),
             fresh=[3761000,3761107],robustness=list(SETTINGS),holdout=list(package["manifest"]),probes=points,
             compare_arch=get(V34/"fields/summary.json")["paired"],at=now())
    assert not LOCK.exists()
    with LOCK.open("x",encoding="utf8",newline="\n")as f:json.dump(stamp,f,indent=2,ensure_ascii=False,allow_nan=False)
    doc,token=locked()
    assert doc==stamp
    print("Frozen",token,len(inputs),"inputs",len(trials),"photos models",len(cases),"sim models",flush=True)


if __name__=="__main__":freeze()
