"""Read-only verification of the local experiment. No training, file writes or network requests."""
from pathlib import Path
from zipfile import ZipFile
import os,sys
os.environ["CUDA_VISIBLE_DEVICES"]="-1"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37.registry import *
from collections import Counter

TOKEN="abd9d5daa2ca3794c71d55c0717344a41a12e10a587c20c4e02831275b512940"
LEGACY="a29839eb2074e2e9610c8f0169a9eaf6e2af1204e83cd86b56a539d0c3aaf41b"
required={}


def remember(paths):
    for name,want in paths.items():
        key=Path(name).resolve().relative_to(ROOT).as_posix()
        assert isinstance(want,str)and len(want)==64,(key,want)
        assert required.setdefault(key,want)==want,key


def snapshot(file):
    x=get(file)
    assert x.get("token",TOKEN)==TOKEN,file
    spec=x.get("spec",{})
    assert spec.get("token",TOKEN)==TOKEN,file
    for name in ("files","inputs","source","outputs","diagnostics"):
        remember(x.get(name,{}))
    for name in ("recipe","source","inputs"):
        remember(spec.get(name,{}))
    return x


def locked_inputs():
    plan,stamp=locked()
    assert stamp==TOKEN
    remember(plan["inputs"])
    protected=get(DATA/"manifest.json")["protected"]
    assert len(protected)==50
    assert all(plan["inputs"][k]==v for k,v in protected.items())
    manifest=ROOT/"dist/Cu-grain-0.4.33-SHA256.txt"
    remember({manifest:LEGACY})
    old={}
    for line in read(manifest).splitlines():
        want,name=line.split("  ",1)
        path=manifest.parent/name
        assert path.resolve().is_relative_to(manifest.parent)
        old[path]=want
    assert len(old)==8
    remember(old)
    print("Freeze",stamp,len(plan["inputs"]),"protected",len(protected),"0.4.33",len(old),flush=True)


def regression():
    base=D/"regression"
    for key in ("primary","errors","groups","run","sensitivity"):snapshot(base/(key+".json"))
    files=snapshot(base/"complete.json")["files"]
    assert len(files)==243
    for f in files:
        index=snapshot(f)
        for part in index["inputs"]:snapshot(part)
    maps=snapshot(base/"raster-qa/complete.json")
    assert len(maps["files"])==243
    ledger=snapshot(D/"ledger.json")
    assert ledger["total"]==393 and sum(ledger["regression"].values())==520
    assert {k:v*14 for k,v in ledger["regression"].items()}==maps["from_maps"]
    assert sum(snapshot(D/"compatibility/checked.json")["checks"].values())==42
    print("Photo maps",maps["from_maps"],"training",ledger["total"],flush=True)


def contexts(stage):
    d=D/"contexts"
    used=snapshot(d/(stage+".json"))["inputs"]
    assert len(used)==(24 if stage=="support"else 36)
    total=Counter()
    for p in used:
        doc=snapshot(p)
        assert len(doc["files"])==len(doc["cases"])
        total[doc["group"]]+=len(doc["files"])
    if stage=="support":
        assert total=={"external":216,"probe":72}
        for name in ("assessed","contact-guard","recount","sources-checked"):snapshot(d/(name+".json"))
    else:
        assert total=={k:84 for k in SETTINGS[1:]}
        snapshot(D/"robust/summary.json")
    print("Additional photos",dict(total),flush=True)


def simulations():
    syn=D/"synthetic"
    for phase,n in (("history",8),("complete",40)):
        index=snapshot(syn/(phase+".json"))
        assert len(index["outputs"])==n,(phase,len(index["outputs"]))
        for q in index["outputs"]:snapshot(q)
    x=snapshot(syn/"report.json")
    audit=snapshot(syn/"audit.json")
    assert audit["rows"]==9720 and audit["values"]==145800
    for suite in SETS:
        assert len(x["summaries"][suite])==30
        assert len(x["summaries"][suite]["cu33"]["size"]["bins"])==5
    print("Simulation summaries",3*30,"field results",108*3*30,flush=True)


def final():
    measurements=snapshot(D/"operation/summary.json")
    assert measurements["samples"]==36 and measurements["selected"]==["cuda"]
    scope=snapshot(D/"operation/scope.json")
    assert not scope["cpu_aggregate"]and scope["change"]["finished_samples"]==measurements["partial_cpu"]
    remember(scope["partial"])
    for device in measurements["selected"]:
        for tag in ("cu33","v35","v36"):
            assert len(snapshot(D/"operation"/device/tag/"summary.json")["results"])==12
        path=D/"operation/large"/device/"summary.json"
        if device=="cuda"and path.with_name("recovery.json").exists():
            path=path.with_name("recovery.json")
            assert not measurements["parity"]["passed"]
        assert len(snapshot(path)["files"])==2
    decision=snapshot(D/"decision.json")
    assert not decision["changed_app"] and not decision["acceptable"]
    assert snapshot(D/"answers.json")["count"]==20
    info=get(D/"bundle.json")
    assert info["token"]==TOKEN and info["files"]==len(info["hashes"])+1
    remember(info["inputs"])
    pack=OUT/"Cu-Grain-0.4.34-0.4.37-reports.zip"
    remember({pack:info["sha256"]})
    remember({OUT/"reports"/k:v for k,v in info["hashes"].items()})
    with ZipFile(pack)as z:
        assert len(z.namelist())==info["files"]
        assert set(z.namelist())==set(info["hashes"])|{"SHA256SUMS.txt"}
        sums=z.read("SHA256SUMS.txt").decode("ascii")
        assert {path:h for h,path in (row.split("  ",1)for row in sums.splitlines())}==info["hashes"]
        for name,want in info["hashes"].items():assert digest(z.read(name))==want,name
    print("Report files",info["files"],"zip",info["sha256"],flush=True)


if __name__=="__main__":
    if not __debug__:raise RuntimeError("Verification requires Python assertions")
    files=list(HERE.rglob("*.py"))
    for script in files:compile(read(script),str(script),"exec")
    locked_inputs()
    regression()
    contexts("support")
    contexts("stress")
    simulations()
    final()
    n=sum(Path(k).stat().st_size for k in required)
    print("Checking SHA-256",len(required),"unique files",n,"bytes",flush=True)
    checked(required)
    print(now(),"verified files",len(required),"bytes",n,"Python sources",len(files),flush=True)
