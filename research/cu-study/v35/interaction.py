"""Paired differences in the balanced 2×3×5 experiment. Never ranks or selects models."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from audit_runs import *
from tables import table,fmt,pct,delta,save
from collections import defaultdict
from itertools import product
from statistics import fmean,stdev

D=OUT/"v35"
KEYS=("f1","weak_recall","precision","unique")
LABELS={"supervised":"지도","teacher":"Mean Teacher","ssl":"Cu 복원 후 지도"}
ARCH={"ds":"DS U-Net","hybrid":"Hybrid"}


def contrasts(lookup,seeds,methods=M,levels=("tile","field")):
    out=[]
    def emit(level,p,group,arch,method,items):
        for m in (*KEYS,*(("doi1_f1","doi2_f1") if level=="field" else ())):
            d=[sum((coef*lookup[(a,u,p,s)][level+"_"+m] for a,u,coef in items)) for s in seeds]
            out.append(dict(level=level,pct=p,contrast=group,arch=arch,method=method,metric=m,
                    mean=fmean(d),sd=stdev(d) if len(seeds)>1 else None,
                    positive=sum(z>0 for z in d),negative=sum(z<0 for z in d),
                    **{"s"+str(s):v for s,v in zip(seeds,d)}))
    for lvl,p in product(levels,B):
        for m in methods:
            emit(lvl,p,"hybrid_vs_ds","both",m,[("hybrid",m,1),("ds",m,-1)])
            if m=="supervised":continue
            for a in A:
                emit(lvl,p,"vs_supervised",a,m,[(a,m,1),(a,"supervised",-1)])
            emit(lvl,p,"interaction","both",m,[("hybrid",m,1),("hybrid","supervised",-1),
                                              ("ds",m,-1),("ds","supervised",1)])
    return out


def table_rows(items):
    index={(x["level"],x["pct"],x["contrast"],x["arch"],x["method"],x["metric"]):x for x in items}
    def find(p,c,a,m,key="f1",level="field"):return index[level,p,c,a,m,key]
    def avg(x):return delta(x['mean'])+" ± "+pct(x['sd'])
    def votes(x):return f"{x['positive']}/3"
    arch,learn,interaction=[],[],[]
    for p,m in product(B,M):
        ar="hybrid_vs_ds"
        lookup=lambda q:find(p,ar,"both",m,q)
        arch.append([str(p)+"%",LABELS[m],avg(lookup("f1")),votes(lookup("f1")),
                 *[delta(lookup(q)["mean"]) for q in ("weak_recall","precision","unique","doi1_f1","doi2_f1")]])
        if m=="supervised":continue
        for a in A:
            lookup=lambda q:find(p,"vs_supervised",a,m,q)
            learn.append([str(p)+"%",ARCH[a],LABELS[m],avg(lookup("f1")),votes(lookup("f1")),
                    *[delta(lookup(q)["mean"]) for q in ("weak_recall","precision","unique","doi1_f1","doi2_f1")]])
        for q in KEYS:
            y=find(p,"interaction","both",m,q)["mean"]
            close(y,find(p,"vs_supervised","hybrid",m,q)["mean"]-find(p,"vs_supervised","ds",m,q)["mean"])
            close(y,find(p,ar,"both",m,q)["mean"]-find(p,ar,"both","supervised",q)["mean"])
        interaction.append([str(p)+"%",LABELS[m],
            *[delta(find(p,"vs_supervised",a,m)["mean"])for a in A],
            avg(find(p,"interaction","both",m)),avg(find(p,"interaction","both",m,"weak_recall"))])
    return arch,learn,interaction


def control():
    sample={}
    for a,m,p,s in product(A,M,B,SEEDS):
        v=.5+(.05 if a=="hybrid" else 0)+(.02 if m=="teacher" else 0)+(.015 if a=="ds" and m=="ssl" else 0)
        sample[a,m,p,s]={prefix+"_"+q:v for q in (*KEYS,"doi1_f1","doi2_f1")for prefix in ("tile","field")}
    rows=contrasts(sample,SEEDS)
    assert len(rows)==450
    for e in rows:
        if e['contrast']=="interaction":close(e["mean"],-.015 if e["method"]=="ssl" else 0.)
    tables=table_rows(rows)
    assert list(map(len,tables))==[15,20,10]


def main():
    control()
    if "--check"in sys.argv:return
    doc=get(D/"independent-records.json")
    assert doc["weights_checked"]==len(doc["rows"])
    entries=[x for x in doc["rows"] if x["arch"] in A and x["method"] in M and x["draw"]==1 and x["epoch"]==32]
    data={(x["arch"],x["method"],x["nominal_budget"],x["seed"]):x for x in entries}
    assert len(data)==len(entries)==90 and set(data)==set(product(A,M,B,SEEDS))
    assert len({x["lr"] for x in entries})==1
    rows=contrasts(data,SEEDS)
    out=OUT/"reports/0.4.35-contrasts.csv"
    save_csv(out,rows)
    arch,learn,interaction=table_rows(rows)
    s=["# 학습 방식과 구조의 효과가 함께 달라지는가",
       "주 묶음의 90개 실행에서 같은 난수 시드끼리 빼고, 그 차이 세 개의 평균과 표본 표준편차를 구했다. 같은 학습률·입력 수·검증 기회를 사용했다. 학습법에 따라 미표시 영상 노출과 계산량이 다르며, 각 모델의 문턱은 타일 검증에서 정한 값을 유지한다. 아래는 개발용 전체 시야다. 시드별 투표는 모집단에서의 성공 확률을 의미하지 않는다.",
       f"논문 1은 [{DOIS[0]}](https://doi.org/{DOIS[0]}), 논문 2는 [{DOIS[1]}](https://doi.org/{DOIS[1]})다. 두 논문의 F1은 별도로 보여 준다. 논문 수가 매우 적어 차이가 우연인지, 같은 장비와 조건에서도 이어질지 추정하기 어렵다. 퍼센트로 보고한 정밀도·약경계의 차이는 %p, F1과 일대일은 100점 척도의 차이다.",
       "## 같은 방식에서 구조만 바꾼 차이", "양수는 Hybrid가 DS U-Net보다 높은 경우다. 마지막 두 열은 논문별 2 px F1 차이다.",
       table(["라벨","학습","F1 차이","양수 시드","약경계","정밀도","일대일","논문 1","논문 2"],arch,left=2),
       "## 구조를 고정하고 학습만 바꾼 차이",
       "같은 구조와 라벨 수의 감독 기준에서 얼마나 달라지는지 계산했다. 이 표는 라벨 100% 지도 기준을 넘었는지 보여 주는 표와 분모가 다르다.",
       table(["라벨","구조","학습","F1 차이","양수 시드","약경계","정밀도","일대일","논문 1","논문 2"],learn,left=3),
       "## 구조별 학습 효과의 차이",
       "각 구조에서 같은 예산의 지도학습을 먼저 뺀 다음 Hybrid의 변화에서 DS의 변화를 뺀 값이 교호작용이다. 음수면 같은 방법을 더했을 때 DS 쪽 변화가 더 크다. 교호작용의 크기와 최고 모델의 절대 성능은 별개의 질문이다.",
       table(["라벨","학습","DS 변화","Hybrid 변화","F1 교호작용","약경계 교호작용"],interaction,left=2),
       "### 검산",
       "같은 차이를 반대 순서로 계산했다. 방식별로 Hybrid에서 DS를 먼저 빼고 지도 기준에서의 구조 차이를 다시 빼도 전 항목이 1e−11 이내 일치했다. 데이터와 순서를 고정해도 구조별 가중치·최적화 경로는 다르다. 다중 비교가 포함된 탐색적 분석이다. 새로운 선정 기준으로 사용하지 않았다.",
       "[시드별 원수치와 검증 차이](../../../target/cu-study/reports/0.4.35-contrasts.csv) · [모든 훈련](../../../target/cu-study/reports/0.4.35-rows.csv) · [시야 평가](../../../target/cu-study/reports/0.4.35-evals.csv)"]
    save(HERE/"v35/INTERACTION.md",s)
    print(len(rows),"paired sensitivity contrasts for",len(data),"training runs")


if __name__=="__main__":main()
