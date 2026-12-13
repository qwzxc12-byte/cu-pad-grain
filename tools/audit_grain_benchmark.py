"""Independent numerical audit and paired field bootstrap for a frozen synthetic comparison.

Reads exported CSV/JSON and the original per-field scales only. It deliberately does not import
model, segmentation, ranking or evaluation code. Restricted to the one-field-per-Die experiment.
"""
import argparse
import csv
import hashlib
import json
import math
from collections import Counter, defaultdict
from pathlib import Path
from statistics import median
import zipfile

import numpy as np


SIDES = ("before", "after")
BANDS = ("small", "middle", "large")
MASKS = ("small_complete", "small_partial", "px_1_3", "px_4_15", "px_16_up")
AVERAGES = ("boundary_f1_2px", "boundary_f1_1px", "boundary_one_to_one_f1_2px",
            "boundary_precision_2px", "boundary_recall_2px", "final_weak_recall",
            "instance_f1_50", "count_error", "size_error")
RATES = {"merge_excess_rate": ("merge_excess","reviewed_count"),
         "split_excess_rate": ("split_excess","reviewed_count"),
         "merged_rate": ("merged","predicted_count"),
         "over_split_rate": ("over_split","reviewed_count"),
         "pooled_weak_recall": ("final_weak_hits","final_weak_pixels"),
         **{k+"_recall": (k+"_matched",k+"_reviewed") for k in BANDS+MASKS}}


def require(test, message):
    if not test:
        raise ValueError(message)


def equals(x, y):
    if x is None or y is None:
        require(x is y, f"Missing value mismatch: {x} vs {y}")
    else:
        require(math.isclose(float(x), float(y), abs_tol=1.e-12, rel_tol=1.e-12), f"Mismatch: {x} vs {y}")


def rows(path):
    with path.open("r", encoding="utf-8-sig", newline="") as stream:
        yield from csv.DictReader(stream)


def cut(sorted_diameters, q):
    pos = q*(len(sorted_diameters)-1)
    lower = math.floor(pos)
    return sorted_diameters[lower]+(pos-lower)*(sorted_diameters[math.ceil(pos)]-sorted_diameters[lower])


def scales(dataset):
    with zipfile.ZipFile(dataset) as z:
        data = json.loads(z.read("manifest.json"))
        require(data["source"] == "synthetic", "Expected synthetic data")
        fields = {}
        for r in data["samples"]:
            if r["split"] != "test":
                continue
            meta = json.loads(z.read(r["dir"]+"/sample.json"))
            require(r["die"] not in fields and r["die"] == r["id"], "Expected independent test fields")
            fields[r["id"]] = {"quality": r["group"], "look": meta["look"], "layout": str(meta["layout"]),
                               "pixel_area": float(meta["px_w_nm"])*float(meta["px_h_nm"])}
    require(len(fields) == 108, "Unexpected test size")
    return fields


def slot(d, area, partial, limits):
    low, high = limits
    size = "small" if d < low else ("large" if d > high else "middle")
    yield size
    if size == "small":
        yield "small_partial" if partial else "small_complete"
    yield "px_1_3" if area <= 3 else ("px_4_15" if area < 16 else "px_16_up")


def read_fields(directory, fields):
    report = json.loads((directory/"comparison.json").read_text(encoding="utf8"))
    require(report["mode"] == "pair" and report["source"] == "synthetic", "Expected synthetic pair mode")
    ids = sorted(fields)
    indexed = {v["sample"]: v for v in report["per_sample"]}
    require(sorted(indexed)==ids and len(report["per_sample"])==len(ids), "Missing field")
    grains = defaultdict(dict)
    diameters = []
    for row in rows(directory/"per-grain.csv"):
        key, method, side = row["sample"], row["method"], row["side"]
        require(method in SIDES and side in ("predicted","reviewed"), "Unexpected row")
        area, diameter = int(row["area_px"]), float(row["ecd_nm"])
        require(area > 0, "Empty grain")
        equals(diameter, math.sqrt(4*area*fields[key]["pixel_area"]/math.pi))
        part = int(row["partly_masked"])
        require(part in (0, 1), "Missing mask label")
        group = grains[method, key, side]
        name = row["grain_id"]
        require(name not in group, "Duplicate grain")
        group[name] = (diameter, area, part, row["matched_id"], int(row["significant_parts"]),
                       row["matched_ecd_relative_error"])
        if method == "before" and side == "reviewed":
            diameters.append(diameter)
    diameters.sort()
    limits = cut(diameters,.1), cut(diameters,.9)
    for k, q in (("d10_nm",.1), ("d50_nm",.5), ("d90_nm",.9)):
        equals(report["distribution"]["reviewed"][k], cut(diameters,q))
    samples = {(r["method"],r["sample"]): r for r in rows(directory/"per-sample.csv")}
    require(len(samples)==2*len(ids), "Incorrect field table")
    result = {}
    for method in SIDES:
        table = []
        for key in ids:
            m = indexed[key][method]
            t = grains[method,key,"reviewed"]
            p = grains[method,key,"predicted"]
            require(t and p, "The study requires complete paired ECD")
            require(t.keys()==grains["before",key,"reviewed"].keys(), "Reviewed ID disagreement")
            totals = Counter()
            for label, (d, area, part, matched, parts, rel) in t.items():
                require((d, area, part) == grains["before",key,"reviewed"][label][:3], "Reference disagreement")
                if matched:
                    require(p[matched][3]==label, "Non-reciprocal match")
                    equals(rel, abs(p[matched][0]/d - 1))
                    totals["matched"] += 1
                else:
                    require(rel == "", "Orphan matches cannot have an ECD deviation")
                for band in slot(d, area, part, limits):
                    totals[band+"_reviewed"] += 1
                    totals[band+"_matched"] += int(bool(matched))
                totals["over_split"] += int(parts >= 2)
                totals["split_excess"] += max(0,parts-1)
            for label, (d, _, _, matched, parts, rel) in p.items():
                if matched:
                    require(t[matched][3]==label, "Duplicate match")
                    equals(rel, abs(d/t[matched][0] - 1))
                totals["merged"] += int(parts >= 2)
                totals["merge_excess"] += max(0,parts-1)
            true_d = median(x[0] for x in t.values())
            pred_d = median(x[0] for x in p.values())
            equals(true_d,m["reviewed_median_ecd_nm"])
            equals(pred_d,m["predicted_median_ecd_nm"])
            equals(len(t),m["reviewed_count"])
            equals(len(p),m["predicted_count"])
            equals(abs(pred_d/true_d-1),m["size_error"])
            equals(abs(len(p)-len(t))/len(t),m["count_error"])
            equals(2*totals["matched"]/(len(t)+len(p)),m["instance_f1_50"])
            for field in ("matched","merged","merge_excess","over_split","split_excess"):
                equals(totals[field],m[field])
            pre, rec = m["boundary_precision_2px"],m["boundary_recall_2px"]
            equals(2*pre*rec/(pre+rec) if pre+rec else 0,m["boundary_f1_2px"])
            weak = m["final_weak_pixels"]
            equals(m["final_weak_hits"]/weak if weak else None,m["final_weak_recall"])
            for k in AVERAGES:
                equals(m[k],samples[method,key][k] or None)
            table.append({**m,**totals})
        columns = set(AVERAGES).union(*RATES.values(),{"matched"})
        result[method] = {k:np.asarray([m.get(k,0) for m in table], dtype=float) for k in columns}
        for k in AVERAGES:
            values = result[method][k]
            observed = float(np.nanmean(values)) if np.isfinite(values).any() else None
            equals(observed,report["die_macro"][method][k])
        for band in BANDS+MASKS:
            stats = report["size_bands" if band in BANDS else "label_coverage"][band]
            equals(result[method][band+"_reviewed"].sum(),stats["reviewed"])
            equals(result[method][band+"_matched"].sum(),stats[method]["matched"])
        for k in ("reviewed_count","predicted_count","merged","merge_excess","over_split","split_excess","matched"):
            equals(result[method][k].sum(),report["totals"][method][k])
    return report, result


def divide(numerator, denominator):
    return np.divide(numerator,denominator,where=denominator!=0,out=np.full_like(numerator,np.nan,dtype=float))


def aggregate(weights, table):
    keys = list(AVERAGES)
    for numerator, denominator in RATES.values():
        keys.extend([numerator,denominator])
    keys = list(dict.fromkeys(keys))
    matrix = np.stack([table[k] for k in keys],axis=1)
    sums = dict(zip(keys, (weights @ np.nan_to_num(matrix)).T))
    counts = dict(zip(keys, (weights @ np.isfinite(matrix).astype(float)).T))
    result = {k:divide(sums[k],counts[k]) for k in AVERAGES}
    result.update({k:divide(sums[num],sums[den]) for k,(num,den) in RATES.items()})
    result["mean_count_size_error"] = (result["count_error"]+result["size_error"])/2
    return result


def number(x):
    return float(x) if np.isfinite(x) else None


def analysis(directory, dataset, repetitions=10000, seed=20261213):
    fields=scales(dataset)
    report, data=read_fields(directory, fields)
    names=sorted(fields)
    n=len(names)
    rng=np.random.default_rng(seed)
    sampled=rng.integers(0,n,size=(repetitions,n))
    freq=np.zeros((repetitions,n),dtype=float)
    np.add.at(freq,(np.arange(repetitions)[:,None],sampled),1.)
    groups={"all":np.ones(n,dtype=bool)}
    for key in ("look","quality","layout"):
        values=np.asarray([fields[k][key] for k in names])
        for value in np.unique(values):
            groups[str(value)]=values==value
    rows=np.vstack([*groups.values(),freq]).astype(float)
    estimates={k:aggregate(rows,v) for k,v in data.items()}
    results={}
    for i,(name,mask) in enumerate(groups.items()):
        methods={side:{k:number(v[i]) for k,v in estimates[side].items()} for side in SIDES}
        for k in SIDES:
            for value in ("predicted_count","reviewed_count","merge_excess","split_excess","merged","over_split",
                          "final_weak_pixels","final_weak_hits","matched",
                          *(b+s for b in BANDS+MASKS for s in ("_reviewed","_matched"))):
                methods[k][value]=int(data[k][value][mask].sum())
        results[name]=dict(n=int(mask.sum()),**methods)
    changes={}
    for metric in estimates["before"]:
        a,b=estimates["before"][metric],estimates["after"][metric]
        delta=(b-a)[len(groups):]
        delta=delta[np.isfinite(delta)]
        valid_after=b[len(groups):]
        valid_after=valid_after[np.isfinite(valid_after)]
        changes[metric]=dict(before=number(a[0]),after=number(b[0]),delta=number(b[0]-a[0]),
                             paired_95=np.percentile(delta,[2.5,97.5]).tolist() if len(delta) else None,
                             after_95=np.percentile(valid_after,[2.5,97.5]).tolist() if len(valid_after) else None,
                             supported_draws=len(delta))
    for k in SIDES:
        for field in ("merge_excess_rate","split_excess_rate","merged_rate","over_split_rate"):
            equals(results["all"][k][field],report["totals"][k][field])
        for field in BANDS:
            equals(results["all"][k][field+"_recall"],report["size_bands"][field][k]["recall"])
    # Include every field even when net gains are driven by a single morphology or quality.
    by_field=[]
    for i,name in enumerate(names):
        methods={side:{k:number(data[side][k][i]) for k in data[side]} for side in SIDES}
        by_field.append(dict(id=name,**fields[name],**methods))
    source=directory/"comparison.json"
    return dict(format="cu-grain-0.4.32-paired/v1",bootstrap_seed=seed,resamples=repetitions,
                checkpoints=report["checkpoints"],test_sha256=report["test_sha256"],
                comparison_sha256=hashlib.sha256(source.read_bytes()).hexdigest(),
                distribution=report["distribution"],boundary_goal=report["boundary_goal"],
                routes=report.get("inference_routes",{}),changes=changes,groups=results,by_field=by_field)


if __name__ == "__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report",type=Path)
    parser.add_argument("dataset",type=Path)
    parser.add_argument("output",type=Path)
    args=parser.parse_args()
    result=analysis(args.report,args.dataset)
    with args.output.open("x",encoding="utf-8") as handle:
        json.dump(result,handle,ensure_ascii=False,allow_nan=False,indent=2)
    print(result["boundary_goal"], result["changes"]["small_recall"])
