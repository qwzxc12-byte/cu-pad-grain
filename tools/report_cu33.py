"""Independent pixel recount and paired uncertainty for the locked 0.4.33 comparison."""
from collections import Counter, defaultdict
import json
from pathlib import Path
import sys

import numpy as np
from scipy import ndimage

sys.path.insert(0,str(Path(__file__).resolve().parent))
from evaluate_cu33 import BOOK, OUT, BASE, WORK, MODELS, NEW, fields, lock_files, digest

K = 10_000
SEED = 20261213
HISTORY = dict(r3="r3",cu31="baseline",cu32="release",photo="real-near-control")
PRIMARY = ["r3","cu31","cu32","cu33"]
LABELS = dict(cu33="0.4.33",r3="0.4.27 R3",cu32="0.4.32",cu31="0.4.31 재학습",photo="0.4.32 사진 보조")
METRICS = ("f1","precision","recall","weak_recall")


def read(path):
    return json.loads(path.read_text("utf8"))


def bounds(numbers):
    return np.quantile(numbers,[.025,.975]).tolist()


def paired(values, den=None):
    """Use the same cluster draws for all variants. Ratios resample numerator and denominator."""
    size = len(next(iter(values.values())))
    idx = np.random.default_rng(SEED).integers(size,size=(K,size))
    estimates, samples = {}, {}
    for k, v in values.items():
        x = np.asarray(v,dtype=float)
        w = np.ones_like(x) if den is None else np.asarray(den[k],dtype=float)
        if x.shape != (size,) or not np.isfinite(x).all() or (w < 0).any() or w.sum()==0:
            raise ValueError("Unpaired data or invalid denominator")
        total = w[idx].sum(1)
        if not total.all():
            raise ValueError("Empty bootstrap denominator")
        samples[k] = x[idx].sum(1)/total
        estimates[k] = float(x.sum()/w.sum())
    table = {}
    for k in values:
        table[k] = dict(value=estimates[k],interval=bounds(samples[k]),
                        differences={q:dict(delta=estimates[k]-estimates[q],interval=bounds(samples[k]-samples[q]))
                                     for q in values if q!=k})
    return table


def independent_counts(labels, f):
    """Build upper/left boundaries independently of grain_nn, and dilate by an exact disk."""
    barrier = np.zeros(labels.shape,bool)
    # Background is not an adjacent grain. A pair needs two positive region IDs.
    for left,right in ((np.s_[:-1,:],np.s_[1:,:]),(np.s_[:,:-1],np.s_[:,1:])):
        a,b=labels[left],labels[right]
        barrier[left] |= (np.minimum(a,b)>0) & (a!=b)
    y,x = np.ogrid[-2:3,-2:3]
    disk = x*x+y*y<=4
    p = barrier & f["valid"]
    t = f["truth"] & f["valid"]
    close_p = ndimage.binary_dilation(p,structure=disk)
    close_t = ndimage.binary_dilation(t,structure=disk)
    c = f["core"]
    w = f["weak"] & t
    return [int((mask&c).sum()) for mask in [p&close_t,p,t&close_p,t,w&close_p,w]]


def papers():
    orig, fs = fields("test")
    papers = sorted(set(f["doi"] for f in fs))
    recorded = {}
    for tag in MODELS:
        item = read(OUT/"test"/tag/"result.json")
        if item["sha256"] != digest(MODELS[tag]):
            raise ValueError("Checkpoint mismatch")
        if tag in HISTORY:
            old = HISTORY[tag]
            ref = read(BASE/"papers"/("pair-"+old+".json"))["results"][old]
            if ref["sha256"] != item["sha256"]:
                raise ValueError("Historic model mismatch")
            item["historical_delta"] = item["paper_macro"]["f1"]-ref["paper_macro"]["f1"]
        counts = defaultdict(list)
        for f, row in zip(fs,item["fields"],strict=True):
            if f["key"] != row["key"] or row["doi"]!=f["doi"]:
                raise ValueError("Misaligned microscope field")
            with np.load(OUT/"test"/tag/(row["key"]+".npz"),allow_pickle=False) as z:
                if str(z["model"])!=item["sha256"]:
                    raise ValueError("Prediction identity mismatch")
                seen = independent_counts(z["labels"],f)
                if seen != row["counts"][:6]:
                    raise ValueError((tag,row["key"],seen,row["counts"]))
                counts[f["doi"]].append(seen)
        for doi, rows in counts.items():
            ph,p,th,t,wh,w = np.sum(rows,0)
            measured = 2*ph*th/(ph*t+th*p) if ph*th else 0.
            if abs(measured-item["papers"][doi]["f1"])>1e-12:
                raise ValueError("Incorrect paper aggregation")
        item["route_counts"]=dict(Counter(r["route"] for r in item["routes"].values()))
        recorded[tag]=item
    metrics={}
    for m in METRICS:
        common=[doi for doi in papers if all(r["papers"][doi][m] is not None for r in recorded.values())]
        metrics[m]=paired({k:[v["papers"][p][m] for p in common] for k,v in recorded.items()})
        if any(abs(r["value"]-recorded[k]["paper_macro"][m])>1e-12 for k,r in metrics[m].items()):
            raise ValueError("Inconsistent macro")
    return dict(doi=papers,models=recorded,measures=metrics)


def synthetic(name):
    docs={k:read(OUT/name/k/"result.json") for k in PRIMARY}
    start = NEW.start if name=="second" else 3261000
    order = [f"synthetic-{i}" for i in range(start,start+108)]
    for k,doc in docs.items():
        if (doc["sha256"]!=digest(MODELS[k]) or [r["id"] for r in doc["rows"]]!=order or
                [r["die"] for r in doc["rows"]]!=order):
            raise ValueError("Die pairing mismatch")
    measures={}
    def by_role(fn):
        return {k:[fn(row["metrics"]) for row in doc["rows"]] for k,doc in docs.items()}
    for m in ("final_f1","final_f1_1px","boundary_precision_2px","boundary_recall_2px","unique_f1",
              "final_weak_recall","instance_f1_50","count_error","size_error"):
        measures[m]=paired(by_role(lambda s:s[m]))
    def reviewed(s):
        return sum(s["size_recall"][size]["reviewed"] for size in ["small","middle","large"])
    for key in ["split_excess","merge_excess"]:
        measures[key]=paired(by_role(lambda s:s["size_recall"][key]), by_role(reviewed))
    for size in ("small","middle","large"):
        measures[size]=paired(by_role(lambda s:s["size_recall"][size]["matched"]),
                              by_role(lambda s:s["size_recall"][size]["reviewed"]))
    contacts,groups={},{}
    for k,doc in docs.items():
        total=Counter()
        conditions=defaultdict(list)
        for row in doc["rows"]:
            total.update(row["contacts"]["weak"])
            for category in row["case"]:
                conditions[category].append(row["metrics"]["final_f1"])
        contacts[k]=dict(total)
        groups[k]={c:dict(n=len(x),f1=float(np.mean(x))) for c,x in conditions.items()}
        if abs(doc["summary"]["final_f1"]-measures["final_f1"][k]["value"])>1e-12:
            raise ValueError("Incorrect weighting")
        for key in ("split_excess","merge_excess"):
            if abs(doc["summary"]["size_recall"][key+"_rate"]-measures[key][k]["value"])>1e-12:
                raise ValueError("Incorrect pooled denominator")
    return dict(measures=measures,weak_contacts=contacts,conditions=groups,
                routes={k:v["routes"] for k,v in docs.items()})


def development():
    groups={}
    for suffix,key in [("","C48x45"),("2","Replica2"),("3","Replica3")]:
        item = read(WORK/"blends"/(key+".json"))
        links = "linksB"+suffix
        baseline = read(WORK/links/"selection.json")
        variant = read(WORK/"synth-fit"/links/"variant-B2.json")
        groups[str(baseline["seed"])] = dict(real=item,prior=baseline["prior"],link_epoch=baseline["winner"],
                                               synthetic=variant["summary"],passed=variant["checks"])
    return dict(seeds=groups,no_extra=read(WORK/"blends/CtrlC.json"),
                baseline=read(WORK/"development/baseline.json"))


def main():
    if read(BOOK/"freeze.json")["inputs"] != lock_files():
        raise ValueError("Frozen inputs changed")
    result = dict(freeze=digest(BOOK/"freeze.json"),bootstrap=dict(seed=SEED,n=K),
                  development=development(),real=papers(),original=synthetic("original"),
                  second=synthetic("second"),probes=read(OUT/"probes/contacts.json"))
    (OUT/"summary.json").write_text(json.dumps(result,indent=2,ensure_ascii=False,allow_nan=False),encoding="utf8")
    for k,m in [("real","f1"),("original","final_f1"),("second","final_f1")]:
        print(k, result[k]["measures"][m]["cu33"])


if __name__=="__main__":
    main()
