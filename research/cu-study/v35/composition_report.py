"""Quantify source-composition sensitivity without treating overlapping draws as independent lots."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v35.composition import schedule,define,job_path,fields_path,AUX,OUT35,SEEDS,WAYS,ARCHS2,DRAWS
from v35.analysis import LABEL,arch_name,pass_labels,ident
from audit_runs import check_epoch,check_macro,save_csv,close
from tables import *
from itertools import product
from statistics import mean,stdev

METRICS=("f1","weak_recall","precision","unique","recall")


def evaluate(records,ref):
    pieces=[]
    lookup={(r["arch"],r["mode"],r["draw"],r["seed"]):r for r in records}
    assert len(lookup)==90
    for a,m,d in product(ARCHS2,WAYS,DRAWS):
        row=dict(arch=a,mode=m,draw=d)
        for lvl in ("tile","full"):
            raw=[lookup[a,m,d,s][lvl] for s in SEEDS]
            base=[lookup[a,"supervised",d,s][lvl] for s in SEEDS]
            means={k:mean(z[k]for z in raw)for k in METRICS}
            dev={k:stdev(z[k]for z in raw)for k in METRICS}
            difference={k:[v[k]-b[k]for v,b in zip(raw,base)] for k in METRICS}
            plus={k:sum(x>0 for x in change)for k,change in difference.items()}
            rel={k:mean(v)for k,v in difference.items()}
            row[lvl]=dict(mean=means,sd=dev,delta=rel,paired=difference,positive=plus,
                          vs_all={k:means[k]-ref[(a,lvl)][k]for k in METRICS},
                          similar=pass_labels(means,ref[(a,lvl)]))
        row["both"]=all(row[l]["similar"]for l in ("tile","full"))
        pieces.append(row)
    result=[]
    for a,m in product(ARCHS2,WAYS):
        v=[r for r in pieces if r["arch"]==a and r["mode"]==m]
        primary=dict(arch=a,mode=m,pass_both=sum(q["both"]for q in v))
        for lvl in ("tile","full"):
            a1=[x[lvl]for x in v]
            values=[x["mean"]["f1"] for x in a1]
            paired=[d for x in a1 for d in x["paired"]["f1"]]
            assert len(paired)==15
            block=dict(avg=mean(values),low=min(values),high=max(values),sd=stdev(values),
                       within=mean(x["sd"]["f1"]for x in a1),
                       avg_vs_same=mean(paired),positive=sum(d>0 for d in paired),
                       high_vs_same=max(paired),low_vs_same=min(paired),
                       draws_positive=sum(x["delta"]["f1"]>0 for x in a1),
                       weak_change=mean(x["delta"]["weak_recall"]for x in a1),
                       precision_change=mean(x["delta"]["precision"] for x in a1))
            close(block["avg_vs_same"],mean(t["delta"]["f1"] for t in a1))
            primary[lvl]=block
        result.append(primary)
    return pieces,result


def validate():
    sample=[]
    baseline={}
    for job in schedule():
        v=.62+.01*job["draw"]+.03*(job["mode"]=="ssl")-.02*(job["mode"]=="teacher")
        x={k:v for k in METRICS}
        sample.append(dict(**job,tile=x,full=x))
        for lvl in ("tile","full"):baseline[job["arch"],lvl]={k:.65 for k in METRICS}
    data,t=evaluate(sample,baseline)
    assert len(data)==30 and len(t)==6
    for row in t:
        if row["mode"]=="ssl":
            close(row["full"]["avg_vs_same"],.03)
            assert row["pass_both"]==5 and row["tile"]["positive"]==15
        elif row["mode"]=="teacher":
            close(row["full"]["avg_vs_same"],-.02)
            assert row["tile"]["positive"]==0
    print("Balanced 90-run source/same-seed check passed")


def main():
    tasks,token=define()
    info=get(AUX/"complete.json")
    assert info["token"]==token
    inputs=get(AUX/"design.json")
    assert len(info["rows"])==90
    doc=get(OUT35/"summary.json")
    dev=get(OUT35/"fields/summary.json")
    reference={}
    for a in ARCHS2:
        k=ident(a,"supervised",100)
        reference[a,"tile"]=doc["groups"][k]["mean"]
        reference[a,"full"]=dev["groups"][k]["primary"]["mean"]
    out=[]
    linked=[]
    for task in tasks:
        key=task["id"]
        run=info["rows"][key]
        root=job_path(task)
        record=get(root/"run.json")
        check_epoch(record)
        assert record["cfg"]["labels"]==34
        assert sha(root/"model.pt")==record["sha256"]==run["sha"]
        f=fields_path(task)/"summary.json"
        fields=get(f)
        assert fields["model"]==run["sha"]
        checked(fields["files"])
        verify=check_macro(fields["results"]["primary"])
        for k in METRICS:
            close(verify[k],run["full"][k]);close(run["tile"][k],record["dev"][k])
        raw=inputs["supports"][str(task["draw"])]
        item=dict(**task,papers=len(raw["papers"]),fields=raw["fields"],valid=raw["valid"],weak=raw["weak"],weight=run["sha"],
                  start=record["started"],end=record["ended"],training_s=record["train_seconds"],
                  validation_s=record["validation_seconds"],gpu_mib=record["max_mib"],process_peak_mib=record["process_peak_mib"])
        item.update({"tile_"+k:v for k,v in run["tile"].items()})
        item.update({"field_"+k:v for k,v in verify.items()})
        out.append(item)
        linked.extend([f,root/"run.json"])
    pieces,summary=evaluate(list(info["rows"].values()),reference)
    rendered=[]
    individual=[]
    for r in summary:
        block=r["full"]
        comp=lambda key:("—" if r["mode"]=="supervised"else key)
        rendered.append([arch_name(r["arch"]),LABEL[r["mode"]],pct(r["tile"]["avg"]),pct(block["avg"]),
                pct(block["low"])+" ~ "+pct(block["high"]),pct(block["sd"]),pct(block["within"]),
                comp(delta(block["avg_vs_same"])),comp(f"{block['positive']}/15"),comp(f"{block['draws_positive']}/5"),
                comp(delta(block["weak_change"])),comp(delta(block["precision_change"])),f"{r['pass_both']}/5"])
    for v in pieces:
        d=inputs["supports"][str(v["draw"])]
        b=v["full"]
        if v["draw"]==1:
            group=ident(v["arch"],v["mode"],25)
            for k in METRICS:close(b["mean"][k],dev["groups"][group]["primary"]["mean"][k])
        individual.append([arch_name(v["arch"]),LABEL[v["mode"]],v["draw"],len(d["papers"]),d["fields"],
                            f"{d['weak']:,}",pct(v["tile"]["mean"]["f1"]),pct(b["mean"]["f1"])+" ± "+pct(b["sd"]["f1"]),
                            *[pct(b["mean"][k])for k in ("precision","weak_recall","unique")],
                            delta(b["delta"]["f1"]),delta(b["vs_all"]["f1"]),"충족" if v["both"] else "미달"])
    common=[]
    for d,s in inputs["supports"].items():
        common.append([d,len(s["papers"]),s["fields"],s["valid"],s["weak"],
                       *[len(set(s["papers"])&set(t["papers"])) for t in inputs["supports"].values()]])
    secs=sum(x["training_s"]for x in out if x["source"]=="extra")
    rows=["# 같은 34타일을 어느 논문에서 고르는가",
        "주 비교의 타일 결과를 확인한 뒤 추가한 구성 민감도 분석이다. 다섯 묶음은 훈련 전에 정한 그대로 사용했다. 주 묶음 18개와 다른 묶음의 Hybrid 12개를 다시 쓰고 60개를 더 학습했다. 추가 순수 학습 시간은 "+fmt(secs/3600)+"시간이었다. 전체 시야를 비교한 추가 실행 수는 72개다. 이 후보들은 새 시험이나 실제 사용 후보 선정에 쓰지 않았다.",
        "## 묶음별 차이와 시드별 차이",
        "타일과 전체 시야 F1은 15개 값의 평균이다. 범위와 묶음 SD는 묶음별 3시드 평균 5개의 변동, 시드 SD는 묶음 안의 세 시드 표본 표준편차를 평균한 값이다. 차이는 동일 구조·동일 묶음·동일 시드의 지도학습을 뺀 값이다. 양수인 수는 개별 비교 15개 또는 묶음 평균 5개에서 셌다. 약경계·정밀도 열의 차이도 전체 시야 기준이다.",
        table(["구조","방법","타일","시야","시야 범위","묶음 SD","시드 SD","차이","양수","양수 묶음","약경계 차이","정밀도 차이","전체 기준 통과"],rendered,2),
        f"전체 감독 기준의 검증 시야 F1은 DS U-Net {pct(reference['ds','full']['f1'])}점, Hybrid {pct(reference['hybrid','full']['f1'])}점이다. 전체 기준 통과는 100% 지도 대비 F1·일대일 하락 1점 이내, 정밀도·약경계 하락 2%p 이내를 검증 타일과 전체 시야에서 모두 충족한 묶음 수다. 다섯 묶음 결과는 독립적인 다섯 개 시험이 아니다.",
        "## 30개 조건", "묶음 1이 주 비교다. 각 묶음은 34타일이며 ±는 시드별 표본 표준편차다.",
        table(["구조","방법","묶음","논문","시야 수","약경계 px","타일 F1","시야 F1","정밀도","약경계","일대일","지도 차이","100% 차이","통과"],individual,2),
        "## 같은 논문이 몇 편 포함됐나",
        table(["묶음","논문","시야","유효 px","약경계 px",*[f"{d}과 겹침" for d in inputs["supports"]]],common),
        "검증 사진은 모두 같은 2편이다. 세 시드는 학습의 변동, 다섯 묶음은 데이터 선택의 변동이다. 25% 감독 조건에도 검증용 24타일의 정답과 다른 훈련용 시야의 미표시 사진을 사용한다. 이 실험에서 현장 라벨 인시의 75%를 줄일 수 있다고 추정할 수 없다.",
        "[추가 계획](composition-plan.md) · [90개 실행 기록](../../../target/cu-study/reports/0.4.35-composition.csv) · [주 비교](RESULTS.md)"]
    save_csv(OUT/"reports/0.4.35-composition.csv",out)
    save(HERE/"v35/COMPOSITION.md",rows)
    put(AUX/"summary.json",dict(token=token,inputs=signature([*linked,AUX/"complete.json",Path(__file__).resolve()]),
                           groups=pieces,summary=summary,seconds=secs))
    print("Verified",len(out),"records. 100% control pass counts",[(r["arch"],r["mode"],r["pass_both"])for r in summary])


if __name__=="__main__":
    validate()
    if "--check"not in sys.argv:main()
