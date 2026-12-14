"""Frozen 35 development predictions. Transfer of operating points between the two papers."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v35.diagnostic import conditions,D,DOIS,close,aggregate,stats,edges,grow,save_csv
from v35.analysis import ident,LABEL,arch_name,SUPPORT,DRAW,CORE,LEARN,BUDGETS,METRICS
from v35.pools import images
from tables import *
from score import CUTS
from itertools import product
import numpy as np
import cv2

LOC=D/"transfer"
ORDER=("f1","weak_recall","precision","unique","quality")
def preference(r):
    return (-r["quality"],-r["precision"],r["cut"])

def repetitions(n,s):
    counts=np.bincount(np.concatenate([images(np.arange(n),s,e) for e in range(1,33)]),minlength=n)
    assert counts.sum()==4352 and len(counts)==n and counts.min()>=32*(136//n)
    return dict(mean=float(np.mean(counts)),minimum=int(min(counts)),maximum=int(max(counts)))

def run(key,fs,stamp):
    folder=D/"fields"/key
    rp=D/"jobs"/key/"run.json"
    fp=folder/"summary.json"
    sp=LOC/(key+".json")
    f=get(fp)
    t=get(rp)
    assert f["model"]==t["sha256"] and f["cut"]==t["dev"]["cut"] and t["epoch"]==32
    src={**stamp,**signature([rp,fp]),**f["files"]}
    checked(f["files"])
    if sp.exists():
        result=get(sp)
        if result["inputs"]!=src: raise ValueError("Source mismatch")
        return result
    by_cut={c:[]for c in CUTS}
    for field in fs:
        k=field["key"]
        with np.load(folder/(k+".npz"),allow_pickle=False)as z:
            p=z["prob"]
            for c in CUTS:
                y=grow(p,field["roi"],c)
                e=dict(doi=field["doi"],key=k,**stats(edges(y),field["truth"],field["valid"],field["weak"],field["core"]))
                by_cut[c].append(e)
                if c==f["cut"]:
                    assert np.array_equal(z["labels"],y)
                    r=next(v for v in f["results"]["primary"]["fields"] if v["key"]==k)
                    assert r["counts"]==e["counts"]
                    close(r["unique"],e["unique"])
    papers={}
    for doi in DOIS:
        papers[doi]=[]
        for c,allrows in by_cut.items():
            rows=[v for v in allrows if v["doi"]==doi]
            val=aggregate(rows)["macro"]
            papers[doi].append(dict(cut=c,**val))
    chosen={k:min(v,key=preference)["cut"] for k,v in papers.items()}
    cross=dict(zip(DOIS,reversed([chosen[d]for d in DOIS])))
    assert all(k!=j and cross[k]==chosen[j]for k,j in zip(DOIS,reversed(DOIS)))
    def select(cuts):
        rows=[v for c,r in by_cut.items()for v in r if cuts[v["doi"]]==c]
        assert len(rows)==4 and len({v["key"] for v in rows})==4
        check=aggregate(rows)
        for doi in DOIS:
            q=next(x for x in papers[doi] if x["cut"]==cuts[doi])
            for l in ORDER[:-1]:close(q[l],check["papers"][doi][l])
        return check["macro"]
    original=select(dict.fromkeys(DOIS,f["cut"]))
    self_score=select(chosen)
    transfer=select(cross)
    for a in ORDER:close(original[a],f["results"]["primary"]["macro"][a])
    curves=[next(o for o in r["options"] if o["cut"]==.30) for r in t["history"]]
    assert [r["epoch"] for r in t["history"]]==[8,16,24,32]
    local_cost=mean(max(x["quality"]for x in items)-next(x["quality"]for x in items if x["cut"]==cross[d]) for d,items in papers.items())
    assert local_cost>=-1e-10
    z=t["cfg"]
    rec=dict(key=key,inputs=src,curves=curves,papers=papers,chosen=chosen,cross=cross,
            original=original,own=self_score,transfer=transfer,local_cost=local_cost,cut=f["cut"],
            repetitions=repetitions(z["labels"],z["seed"]))
    put(sp,rec)
    return rec

def main():
    fs=conditions()
    stamp=signature([Path(__file__).resolve(),HERE/"v35/transfer-plan.md",HERE/"v35/pools.py",HERE/"score.py",
                     HERE/"v35/diagnostic.py",D/"summary.json",D/"fields/recommendation.json"])
    blocks=[]
    detailed=[]
    report=[]
    curves=[]
    shots={}
    for a,p,m in product(("ds","hybrid"),BUDGETS,LEARN):
        k=ident(a,m,p)
        jobs=[run(f"{k}-s{s}",fs,stamp)for s in SEEDS]
        measured=[]
        for j,s in zip(jobs,SEEDS):
            shots[p,s]=j["repetitions"]
            assert j["chosen"]==dict(zip(DOIS,reversed([j["cross"][r]for r in DOIS])))
            measured.append(dict(run=j["key"],arch=a,mode=m,labels_pct=p,seed=s,main=j["cut"],
                        **{f"paper{i+1}_cut":j["chosen"][d]for i,d in enumerate(DOIS)},
                        **{f"tile_epoch{8+8*i}":r["f1"]for i,r in enumerate(j["curves"])},
                        **{f"{cat}_{key}":j[cat][key]for cat in ("original","own","transfer")for key in ORDER},
                        cost=j["local_cost"],**{"repeat_"+q:v for q,v in j["repetitions"].items()}))
        detailed+=measured
        c=[mean(j["curves"][i]["f1"]for j in jobs)for i in range(4)]
        f=[mean(j[r]["f1"] for j in jobs)for r in ("original","own","transfer")]
        score=dict(id=k,f1=f,curve=c,agree=sum(j["chosen"]==j["cross"]for j in jobs),
            cost=mean(j["local_cost"]for j in jobs),
            weak=mean(j["transfer"]["weak_recall"]-j["original"]["weak_recall"]for j in jobs),
            precision=mean(j["transfer"]["precision"]-j["original"]["precision"]for j in jobs))
        blocks.append(score)
        hdr=[arch_name(a),f"{p}%",LABEL[m]]
        report.append([*hdr,*map(pct,f),delta(f[2]-f[0]),delta(score["weak"]),delta(score["precision"]),
                    f"{score['agree']}/3",pct(score["cost"])])
        curves.append([*hdr,*map(pct,c),delta(c[3]-c[2])])
        print(k,score["agree"],round(score["cost"],5),flush=True)
    assert len(blocks)==30 and len(detailed)==90
    nm="0.4.35-transfer.csv"
    save_csv(OUT/"reports"/nm,detailed)
    put(LOC/"summary.json",dict(inputs=stamp,blocks=blocks,doi=DOIS,runs=detailed))
    rpt=[]
    for p in BUDGETS:
        support=SUPPORT[str(DRAW)][str(p)]
        n=len(support["indices"])
        rpt.append([f"{p}%",n,support["fields"],len(support["papers"]),fmt(4352/n,1),
                    min(shots[p,s]["minimum"]for s in SEEDS),max(shots[p,s]["maximum"]for s in SEEDS),
                    pct(support["weak"]/support["edge"])])
        for s in SEEDS:close(shots[p,s]["mean"],4352/n)
    mismatches=sum(v["paper1_cut"]!=v["paper2_cut"] for v in detailed)
    cost=mean(v["cost"]for v in detailed)
    dif=[v["transfer_f1"]-v["original_f1"]for v in detailed]
    tot=sum(v["tile_epoch32"]>v["tile_epoch24"]for v in detailed)
    doc=["# 다른 논문에서 고른 문턱을 그대로 쓰면",
        f"기존 2편의 검증용 사진으로 다시 계산한 90개 모델에서 출처별 문턱이 달라진 경우는 **{mismatches}개**였다. 한 편에서 고른 문턱을 다른 편에 적용하고 반대 방향도 확인하면, 각각 그 출처에서 고른 경우보다 종합 점수가 평균 {pct(cost)}점 낮다. 원래 타일 검증으로 정한 문턱과 비교한 전체 사진의 경계 F1 차이는 평균 {delta(mean(dif))}점, 학습별 범위는 {delta(min(dif))}~{delta(max(dif))}점이다.",
        "문턱이 낮아지면 희미한 선으로도 영역이 나뉠 수 있고 같은 결정립 안에 가짜 경계가 생길 수도 있다. 검증 출처가 둘뿐이다. 이 값은 다른 촬영 조건에 한 문턱을 쓰는 데 따른 민감도이며, 새 시료에서의 오차 추정치는 아니다. 후보를 다시 선정하지 않았다.",
        "## 출처에 따른 전이",
        "주 비교 90개 모델에 대해 전체 시야 4장씩 기존 문턱의 영역 번호와 경계 적중 수가 재계산 결과와 일치했다. 각 조건은 3시드 평균이다. 원래는 주 비교 타일 문턱, 자체는 평가할 논문에서 가장 좋은 종합점수를 준 문턱, 교차는 상대 논문에서 고른 문턱의 F1이다. Δ는 교차에서 원래 값을 뺀 차이다. 일치는 두 논문이 같은 문턱을 고른 횟수다. 종합 손실은 두 논문별로 자체 종합점수에서 교차 종합점수를 뺀 후 평균했다. 일대일 지표는 이 손실에서만 각 논문 안에서 평균한다.",
        table(["구조","라벨","학습","원래","자체","교차","ΔF1","Δ약경계","Δ정밀도","일치","종합 손실"],report,3),
        "## 지도 타일 제시 횟수",
        "모든 주 비교에서 원본을 변형해 한 번에 4장씩 1,088번 갱신했다. 표는 원래 표집 순서를 다시 계산한 결과다. 최솟값과 최댓값은 세 시드·선택된 타일을 통틀어 원래 타일 한 장이 제시된 횟수다. 반지도학습의 미표시 입력과 자기지도 사전학습은 별도다. 약한 선 비율은 훈련 원본의 전체 표시선 중 약한 선 화소의 비중이다.",
        table(["라벨","타일","시야","논문","장당 평균","최소","최대","약한 선 %"],rpt),
        "## 전체 시야 검증과 분리한 타일 학습 경과",
        f"문턱 0.30을 유지했을 때 24회에서 32회까지 검증 F1이 오른 모델은 {tot}/90개다. 이 기록으로 훈련 종료 시점이나 시드·가중치를 바꾸지 않았다. 8회 선별의 순위가 충분히 훈련한 결과와 달라질 수 있다.",
        table(["구조","라벨","학습","8회","16회","24회","32회","24→32"],curves,3),
        "CSV의 논문 순서는 "+"와 ".join(DOIS)+"다. [시드별 수치](../../../target/cu-study/reports/"+nm+") · [계획](transfer-plan.md) · [주 연구](RESULTS.md)"]
    save(HERE/"v35/TRANSFER.md",doc)
    print(mismatches,pct(cost),delta(mean(dif)),delta(min(dif)),delta(max(dif)),tot,flush=True)

if __name__=="__main__":
    cv2.setNumThreads(1)
    main()
