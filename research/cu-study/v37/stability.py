"""Paired full-field robustness on the same coordinates. No best-condition or model selection."""
from pathlib import Path
import sys,os
os.environ["CUDA_VISIBLE_DEVICES"]="-1"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37.contexts import ROOT37,STRESS,by_id
from v37.contrasts import *
from history import historical_fields
from predict import evaluate_map
from domain import edges
from score import aggregate
from collections import Counter
from statistics import mean,stdev

LABEL={"nominal":"원본","contrast":"저대비","bright":"밝기 +30","slope":"조명 기울기","noise":"가우스 잡음",
       "blur":"흐림","resample":"해상도 절반"}
TAGS=("cu33","v36","ds","segformer","hybrid")
assert set(TAGS)==set(TREATMENTS)
KEYS=(*CORE,"f1_1","strong_recall","distance_px","p95_distance_px")


def standard(method):
    if method in ("cu33","v36"):return view(method)
    item=get(IDX/(SINGLE[method][1]+".json"))
    assert item["job"]["stage"]==34 and "-r0-"in item["job"]["name"]
    return item["results"]["common"]


def collect(fields,condition,method):
    item=get(ROOT37/condition/method/"summary.json")
    checked(item["files"])
    out=[]
    for f in fields:
        b,info=by_id(condition,method,f["key"])
        if method not in ("cu33","v36"):assert info["cut"]==.30
        y=b["labels"]
        assert y.shape==f["roi"].shape and not y[~f["roi"]].any()
        out.append(dict(evaluate_map(f,edges(y),True),trace=info))
    return aggregate(out)


def main():
    spec,token=locked()
    proof=get(ROOT37/"stress.json")
    assert proof["spec"]["token"]==token
    checked(proof["inputs"])
    media=get(STRESS/"inputs.json")
    checked(media["files"])
    fs=historical_fields()
    report={}
    summary={}
    csv=[]
    details=[]
    for m in TAGS:
        values={}
        for c in SETTINGS:
            y=standard(m)if c=="nominal"else collect(fs,c,m)
            recompute(y,14)
            values[c]=y
            aligned([standard("cu33"),y])
            for f,base in zip(y["fields"],values["nominal"]["fields"],strict=True):
                csv.append(dict(method=m,condition=c,key=f["key"],doi=f["doi"],reference=f["counts"][3],
                        weak_px=f["counts"][5],valid=f["counts"][6],delta=f["f1"]-base["f1"],
                        route=f.get("trace",{}).get("route","cu_microscope"if m in ("v36","cu33")else "watershed"),**derive([f])))
        report[m]=values
        low=min(SETTINGS,key=lambda c:values[c]["macro"]["f1"])
        q=values["nominal"]["macro"]
        point=min(values["nominal"]["papers"].items(),key=lambda item:item[1]["f1"])
        worst=min(((k,t,u["f1"])for k,r in values.items() for t,u in r["papers"].items()),key=lambda x:x[2])
        stability=values[low]["macro"]["f1"]
        summary[m]=dict(mean_f1=mean(v["macro"]["f1"]for v in values.values()),
             worst_condition=low,worst_f1=stability,max_drop=q["f1"]-stability,
             lowest_doi=point[0],lowest_doi_f1=point[1]["f1"],worst_combination=worst,
             contrasts={k:pairset(v,values["nominal"],CORE)for k,v in values.items()})
        print(m,low,pct(stability),"drop",pct(q["f1"]-stability),flush=True)
    for c in SETTINGS:
        for m in TAGS:
            x=report[m][c]
            prior=report[m]["nominal"]
            d=summary[m]["contrasts"][c]
            details.append([LABEL[c],NAMES_REAL[m],*[pct(x["macro"][k])for k in CORE],delta_ci(d["f1"]),delta_ci(d["weak_recall"])])
    rates=[]
    routes={}
    for c in SETTINGS:
        v=report["cu33"][c]
        trial=report["v36"][c]
        counter=Counter(r["trace"]["route"]for r in v["fields"])
        routes[c]=dict(counter)
        if c!="nominal":
            second=Counter(r["trace"]["route"] for r in trial["fields"])
            assert second==counter
        inputs=[r for r in media["rows"]if r["condition"]==c]
        assert len(inputs)==14
        rates.append([LABEL[c],fmt(mean(t["mean"]for t in inputs),1),fmt(mean(t["deviation"]for t in inputs),1),
             pct(mean(t["saturated"]for t in inputs)),counter["cu_affinities"],*[pct(report[m][c]["macro"]["f1"])for m in TAGS],
             delta_ci(paired(trial,v))])
    guard=[]
    failures=[]
    for m,s in summary.items():
        guard.append([NAMES_REAL[m],LABEL[s["worst_condition"]],pct(s["worst_f1"]),pct(s["max_drop"]),
                    s["lowest_doi"],pct(s["lowest_doi_f1"]),LABEL[s["worst_combination"][0]],pct(s["worst_combination"][2])])
        z=min((p for p in csv if p["method"]==m),key=lambda q:q["delta"])
        failures.append([NAMES_REAL[m],z["key"],LABEL[z["condition"]],pct(z["f1"]),delta(z["delta"]),pct(z["precision"]),pct(z["weak_recall"])])
    low_rank=sorted(TAGS,key=lambda k:(-summary[k]["worst_f1"],summary[k]["max_drop"]))
    drop_rank=sorted(TAGS,key=lambda k:(summary[k]["max_drop"],-summary[k]["worst_f1"]))
    current=report["cu33"]
    enhanced=report["v36"]
    doc=["# 촬영 조건을 바꾸면 경계를 얼마나 잃는가",
      f"같은 7편에서 원본과 6개 변형 중 가장 낮은 F1이 높은 쪽은 {NAMES_REAL[low_rank[0]]}({pct(summary[low_rank[0]]['worst_f1'])}점)이다. 원본 대비 최대 하락폭이 가장 작은 조건은 {NAMES_REAL[drop_rank[0]]}({pct(summary[drop_rank[0]]['max_drop'])}점)이다. 두 순위는 다른 질문에 답한다. 첫 시드를 사용한 5가지 조건의 점검이다.",
      "## 원본과 변형별 F1",
      table(["조건","평균 밝기","밝기 SD","0·255 %","연결 경로",*[NAMES_REAL[m]for m in TAGS],"V−기존 [95%]"],rates),
      "평균 밝기와 밝기 표준편차는 검수 화소에서 계산한 14시야 평균이다. 연결 경로는 기존 분기가 현미경용 대신 거리별 연결 경로를 선택한 시야 수다. 0.4.33과 V 보강은 제품 분기·병합까지 포함하며 DS·SegFormer 계열·Hybrid는 같은 0.0006 학습률과 문턱 0.30에서 유역분할을 적용한 대조다. 제품 비교와 구조 대조의 처리 과정이 다르다.",
      "## 조건과 출처별 하한",table(["방법","최저 조건","최저 F1","최대 하락","원본 최저 논문","논문 F1","교차 최저 조건","교차 최저 F1"],guard),
      "교차 최저는 7가지 입력 조건 × 7편 논문 조합에서 최솟값이다. 자료가 약한 조건을 찾는 탐색적 진단으로 사용한다.",
      "## 개별 사진에서 가장 크게 떨어진 예",table(["방법","시야","조건","변형 F1","ΔF1","정밀도","약경계"],failures),
      "## 지표별 차이",table(["조건","방법","F1","정밀도","재현율","약경계","일대일","원본 대비 [95%]","원본 대비 약경계 [95%]"],details,2),
      "원본과 변형을 동일한 좌표에서 비교했다. 같은 검수 범위와 정답을 재사용해 14장마다 원래 전처리 결과도 일치하는지 확인했다. 8비트에서 128을 중심으로 대비 55%, 밝기 +30, 좌우 ±35 선형 기울기, 표준편차 8의 독립 잡음, σ 1.35 px 가우스 흐림, 면적 평균으로 가로·세로를 절반에 가깝게 줄였다가 선형 복원한 조건이다. 범위를 벗어나는 화소는 0과 255로 잘랐다.",
      "심한 열화로 원래 선이 더 이상 보이지 않을 수 있다. 실제 다른 장비나 배율에서 찍은 표본이 늘어나는 것은 아니다. 변형의 평균이나 최고점을 원본의 목표 달성 여부에 사용하지 않았다.",
      "[시야별 차이](../../../target/cu-study/reports/0.4.37-stability.csv) · [검출기별 박막](CAMERA.md) · [고정 조건](plan.md)"]
    save(HERE/"v37/STABILITY.md",doc)
    save_csv(OUT/"reports/0.4.37-stability.csv",csv)
    put(STRESS/"summary.json",dict(token=token,inputs=signature([Path(__file__).resolve(),ROOT37/"stress.json",STRESS/"inputs.json",
                  REG/"primary.json"]),summary=summary,full=report,gate=routes,by_floor=low_rank,by_drop=drop_rank))

if __name__=="__main__":main()
