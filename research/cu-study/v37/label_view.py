"""Label budget sensitivity. These relative comparisons are confined to one architecture and budget split."""
from pathlib import Path
import sys,os
os.environ["CUDA_VISIBLE_DEVICES"]="-1"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37.contrasts import *
from itertools import product
from statistics import mean,stdev
from viewer import STATIC,REPORT

ARCHS={"ds":"DS U-Net","hybrid":"Hybrid"}
METHOD={"supervised":"지도학습","teacher":"Mean Teacher","ssl":"복원 후 지도학습"}
RATIOS=[10,25,50,75,100]
LIMIT={"f1":1,"precision":2,"weak_recall":2,"unique":1}


def main():
    info=get(REG/"groups.json");assert info["token"]==sha(LOCK)
    checked(info["inputs"])
    archival={r["key"]:r for r in get(V35/"comparison.json")["budgets"]["rows"]}
    trial={r["key"]:r for r in info["budgets"]["rows"]}
    assert len(trial)==30 and set(trial)==set(archival)
    rows=[]
    for a,m,n in product(ARCHS,METHOD,RATIOS):
        key=f"{a}-{m}-p{n}-d1"
        t=trial[key];r=archival[key]
        g=info["groups"][key]
        assert all(r[k]==t[k]for k in ("labels","n_fields","sources","arch","mode","pct"))
        assert t["dev_pass"]==r["pass_both"]
        saved=[]
        for seed in SEEDS:
            rec=get(IDX/(key+f"-s{seed}.json"))
            assert rec["job"]["seed"]==seed and rec["job"]["group"]==key
            saved.append(rec["results"]["primary"])
        attrs={}
        for k in CORE:
            v=t["stats"][k]
            values=[q["macro"][k]for q in saved]
            close(mean(values),v["mean"]);close(stdev(values),v["sd"])
            close(v["mean"],g["primary"]["stats"][k]["mean"])
            attrs[k]=dict(test=100*v["mean"],sd=100*v["sd"],dev=100*r["full"]["mean"][k],devSD=100*r["full"]["sd"][k])
        ref=trial[f"{a}-supervised-p100-d1"]
        differences={k:100*(t["stats"][k]["mean"]-ref["stats"][k]["mean"])for k in LIMIT}
        close(100*t["entire"]["delta"],differences["f1"])
        assert all(differences[k]>=-v for k,v in LIMIT.items())==t["test_pass"]
        def diff(which):
            item=t[which]
            return [100*z for z in (item["delta"],*item["ci"])]
        rows.append(dict(arch=a,mode=m,pct=n,count=t["labels"],papers=t["sources"],fields=t["n_fields"],
                    stats=attrs,same=diff("same"),entire=diff("entire"),differences=differences,
                    dev=t["dev_pass"],test=t["test_pass"],both=t["joint"]))
    all_data=dict(arch=ARCHS,methods=METHOD,keys={k:LABELS[k]+(" 재현율"if k=="weak_recall"else " F1"if k=="unique"else"")for k in CORE},
                  ratios=RATIOS,limits=LIMIT,rows=rows)
    doc=read(STATIC/"label.html").replace("@@STYLE@@",read(STATIC/"frame.css")).replace("@@SCRIPT@@",read(STATIC/"label.js"))
    frame=read(STATIC/"frame.html")
    mast=frame[frame.index("<header>"):frame.index("<main")].replace("@@VERSION@@","0.4.37  /  라벨 효율")
    doc=doc.replace("@@MAST@@",mast.replace("사진 비교","라벨 수").replace("판독 기준","해석 범위"))
    assert doc.count("@@")==2
    doc=doc.replace("@@DATA@@",json.dumps(all_data,ensure_ascii=False,separators=(",",":"),allow_nan=False).replace("<","\\u003c"))
    dest=REPORT/"0.4.37-labels.html"
    dest.write_text(doc,encoding="utf8",newline="\n")
    meta=dict(path=dest.as_posix(),sha=sha(dest),size=dest.stat().st_size,token=sha(LOCK),rows=len(rows),seeds=3)
    put(D/"0.4.37-labels-view.json",meta)
    print(meta)


if __name__=="__main__":main()
