"""Reproduce v33 frozen development checks, old real regression, unseen probes and synthetic tests."""
import argparse
from collections import Counter
from datetime import datetime, timezone
import json
from pathlib import Path
import sys
from time import monotonic
import zipfile

import numpy as np
import torch

sys.path.insert(0, str(Path(__file__).resolve().parent))
from audit_public_boundaries import load_split, score, SPLITS
from audit_cu_probes import evaluate as probe_eval
from audit_grain_contacts import contact_table, summarize_contacts
import benchmark_small_grains as generator
from grain_annotation import trained_model, boundary_scores
from grain_splits import lineage, check_label_splits, merge
import grain_nn as nn
from train_cu_decoder import R3, PAPER, ADD
from train_cu_links import data, assess, collect, digest
from freeze_cu_model import NAME, WORK, BASE
from r3_pair import segment

RUNNER = Path("dist/cu-grain-preprocess-0.4.33.exe")
BOOK = Path("research/cu-0.4.33")
OUT = Path("target/verification-0.4.33")
FINAL = Path("dist/cu-0.4.33")/NAME
MODELS = dict(cu33=FINAL, r3=R3,
              cu32=BASE/"models/r3-0.4.32-720-public-20261201.pt",
              cu31=BASE/"models/r3-0.4.31-72-20261201.pt",
              photo=BASE/"models/r3-real-near-control-20261201.pt")
NEW = range(3361000,3361108)
EXPECTED = "4d8a46acff3d2104bc6c108befeaebb3dc370c73d61aaa47eb473e2fb5519b00"


def lock_files():
    tools = Path("tools")
    scripts = [tools/(name+".py") for name in (
        "grain_nn","grain_annotation","grain_contours","grain_cu","grain_links","cu_affinity",
        "grain_splits","train_cu_links","audit_public_boundaries","audit_cu_probes",
        "audit_grain_contacts","benchmark_small_grains","cu_microscopy",
        "label192/common192","evaluate_cu33","freeze_cu_model")]
    scripts += sorted((tools/"r3_pair").glob("*.py"))
    paths = [*scripts, *MODELS.values(), RUNNER, PAPER, ADD, BASE/"expanded.zip",
             BASE/"benchmark.zip", tools/"r3_pair/pair-lr-ds-fold0.json",
             *(BOOK/n for n in ["sources.json","contacts.json","annotations.json","protocol.md","selection.md"])]
    return {p.as_posix():digest(p) for p in paths}


def freeze():
    info = lock_files()
    if info[FINAL.as_posix()] != Path("models/cu-0.4.33/final.sha256").read_text().strip():
        raise ValueError("Unconfirmed final model")
    if info[(BASE/"benchmark.zip").as_posix()] != EXPECTED:
        raise ValueError("Historical ZIP differs")
    dev = nn.json_read(OUT/"dev-check.json")
    if not dev["pass_check"] or dev["model"] != info[FINAL.as_posix()]:
        raise ValueError("Development reproduction required")
    with (BOOK/"freeze.json").open("x",encoding="utf8") as stream:
        json.dump(dict(time=datetime.now(timezone.utc).isoformat(),inputs=info,
                       synthetic=[NEW.start, NEW.stop-1],dev=dev), stream, indent=2)
    print("frozen",digest(BOOK/"freeze.json"))


def infer(model, raw, contrast, roi):
    trace = {}
    start = monotonic()
    prob = boundary_scores(model, contrast)
    links = getattr(model, "grain_links", None)
    labels = segment(prob, raw, roi, links=links, contrast=contrast, trace=trace)
    if hasattr(links, "cu_profile") and trace["route"] not in ("cu_affinities","cu_microscope"):
        raise ValueError("Unexpected v33 route")
    trace["seconds"] = monotonic()-start
    return labels, prob, trace


def cached(folder, key, model, raw, contrast, roi):
    path = folder/(key+".npz")
    if not path.is_file():
        labels, prob, trace = infer(model, raw, contrast, roi)
        temp = path.with_suffix(".partial")
        with temp.open("wb") as stream:
            np.savez_compressed(stream, labels=labels, ds=prob, trace=json.dumps(trace),
                                model=model.starting_checkpoint_sha256)
        temp.replace(path)
    with np.load(path,allow_pickle=False) as z:
        if str(z["model"]) != model.starting_checkpoint_sha256 or z["labels"].shape != raw.shape:
            raise ValueError("Wrong cache")
        return z["labels"], json.loads(str(z["trace"]))


def fields(role):
    orig = load_split(PAPER, OUT/"field-source", role)
    records = orig.field_sets(SPLITS[role])
    expected = (4,24,2) if role == "tune" else (14,25,7)
    if (len(records),sum(len(f["tiles"]) for f in records),len(set(f["doi"] for f in records))) != expected:
        raise ValueError("Unexpected public evaluation set")
    return orig, records


def papers(tag, model, role):
    orig, records = fields(role)
    check_label_splits(orig.ROOT, [(role,SPLITS[role])],model.split_lineage)
    folder = OUT/role/tag
    folder.mkdir(parents=True,exist_ok=True)
    predictions, routes = [], {}
    for i, f in enumerate(records):
        raw = nn.read_gray(orig.ROOT/"fields"/f["key"]/"input/image.pgm")
        labels, trace = cached(folder,f["key"],model,raw,f["contrast"],f["roi"])
        predictions.append(labels)
        routes[f["key"]] = trace
        print(role,tag,i+1,f["key"],trace["route"],round(trace["seconds"],2),flush=True)
    result = dict(routes=routes,sha256=model.starting_checkpoint_sha256,**score(orig,records,predictions))
    nn.json_write(folder/"result.json", result)
    print(tag, result["paper_macro"], flush=True)
    return result


def develop():
    model, _ = trained_model(FINAL, "cuda", fingerprint=True)
    expected = nn.json_read(WORK/"blends/C48x45.json")
    got = papers("cu33",model,"tune")
    test = [abs(v-expected["paper_macro"][k])<1e-8 for k,v in got["paper_macro"].items()]
    check = nn.json_read(WORK/"synth-fit/linksB/variant-B2.json")
    detail = []
    for row in collect(data(BASE)[1]):
        labels, _, trace = infer(model,row["raw"],row["raw"],row["roi"])
        if trace["route"] != "cu_affinities":
            raise ValueError("Unexpected validation route")
        detail.append(assess(row,labels))
    stats = nn.selection_metrics(nn.summarize(detail))
    test += [abs(stats[k]-check["summary"][k])<1e-8 for k in
             ["final_f1","final_weak_recall","instance_f1_50","selection_loss"]]
    result = dict(model=digest(FINAL),pass_check=all(test),paper=got["paper_macro"],
                  synth=stats,checks=test)
    print("Development",test,stats["final_f1"],flush=True)
    nn.json_write(OUT/"dev-check.json",result)
    if not all(test):
        raise ValueError("Check deployed model parity")


def synthetic_inputs():
    """Generate the second set only after the lock. Preserve the first benchmark byte for byte."""
    folder = OUT/"second"
    if not (folder/"manifest.json").exists():
        nn.run_rust(RUNNER,"synthetic-test",folder,str(NEW.start),str(len(NEW)))
    roots = {"original":OUT/"original","second":folder}
    original = roots["original"]
    with zipfile.ZipFile(BASE/"benchmark.zip") as z:
        rows = [r for r in json.loads(z.read("manifest.json"))["samples"] if r["split"]=="test"]
        for r,seed in zip(rows,generator.SPLITS["test"],strict=True):
            if r["id"]!=r["dir"] or r["id"]!=f"synthetic-{seed}":
                raise ValueError("Wrong original assignment")
            item = original/r["id"]
            item.mkdir(parents=True,exist_ok=True)
            for name in (*generator.FIELDS,"sample.json"):
                path=item/name
                blob=z.read(r["dir"]+"/"+name)
                if not path.exists():
                    path.write_bytes(blob)
                if path.read_bytes()!=blob:
                    raise ValueError("Modified original field")
    sets = dict(original=rows,second=nn.json_read(folder/"manifest.json")["samples"])
    training,tune=data(BASE)
    limits=nn.tune_size_limits(tune)
    registry = generator.SampleRegistry()
    for row in training+tune:
        registry.add(row,nn.json_read(row["path"]/"sample.json"))
    seen=set()
    for name, records in sets.items():
        for i,(item,seed) in enumerate(zip(records, NEW if name=="second" else generator.SPLITS["test"], strict=True)):
            p=roots[name]/item["dir"]
            if not p.resolve().is_relative_to(roots[name].resolve()):
                raise ValueError("Invalid source")
            row,meta,_ = generator.synthetic_row(seed,"test",item,lambda k:(p/k).read_bytes())
            meta=generator.scenario(i,row,meta)
            registry.add(row,meta)
            if row["original"] in seen:
                raise ValueError("Duplicate field")
            seen.add(row["original"])
            roi,valid,truth=nn.labeled_region(dict(**row,path=p))
            job=OUT/"prepared"/row["id"]
            if not (job/"contrast.pgm").exists():
                nn.run_rust(RUNNER,"prepare",p,job)
            records[i]=dict(**row,path=p,limits=limits,condition=[meta[k] for k in ("preset","look","layout","case")],
                            contrast=nn.read_gray(job/"contrast.pgm"),field=meta["field"])
    return sets


def synthetic(tag, model, name, rows):
    folder=OUT/name/tag
    folder.mkdir(parents=True,exist_ok=True)
    merge(model.split_lineage,lineage(rows))
    results=[]
    for i, row in enumerate(rows):
        p=row["path"]
        roi,valid,truth=nn.labeled_region(row)
        raw=nn.read_gray(p/"image.pgm")
        weak=nn.optional_mask(p/"weak.pgm",raw.shape)
        labels,trace=cached(folder,row["id"],model,raw,row["contrast"],roi)
        entry=assess(dict(**row,truth=truth,valid=valid,weak=weak,area=nn.pixel_area_nm2(row)),labels)
        entry["metrics"]["unique_f1"]=nn.strict_boundary_f1(nn.label_boundaries(labels)&valid,
                                                            nn.label_boundaries(truth)&valid)
        entry["contacts"]=summarize_contacts(contact_table(truth,labels,valid,weak))
        results.append(dict(**entry,route=trace,case=row["condition"]))
        if (i+1)%12==0:
            print(name,tag,i+1,flush=True)
    report=dict(rows=results,sha256=model.starting_checkpoint_sha256,
                routes=dict(Counter(item["route"]["route"] for item in results)),summary=nn.summarize(results))
    print(tag,name,report["summary"]["final_f1"],report["routes"],flush=True)
    nn.json_write(folder/"result.json",report)


def main():
    cli=argparse.ArgumentParser(description=__doc__)
    cli.add_argument("step",choices=["develop","freeze","real","synthetic","probes"])
    opt=cli.parse_args()
    torch.set_num_threads(2)
    torch.backends.cudnn.benchmark=False
    if opt.step=="develop":
        return develop()
    if opt.step=="freeze":
        return freeze()
    if lock_files()!=nn.json_read(BOOK/"freeze.json")["inputs"]:
        raise ValueError("One or more frozen files differ")
    if opt.step=="probes":
        return probe_eval(WORK/"stage",OUT/"probes",{k:MODELS[k] for k in ("r3","cu32","cu33")},"cuda")
    sets=synthetic_inputs() if opt.step=="synthetic" else None
    for tag,path in MODELS.items():
        if sets and tag=="photo":
            continue
        model,_=trained_model(path,"cuda",fingerprint=True)
        if sets:
            for key,rows in sets.items():
                synthetic(tag,model,key,rows)
        else:
            papers(tag,model,"test")
        del model


if __name__ == "__main__":
    main()
