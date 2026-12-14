"""Post-lock sensitivity analysis. Only reaggregate immutable counts. No extra arm or threshold."""
from pathlib import Path
import os,sys
os.environ["CUDA_VISIBLE_DEVICES"]="-1"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37.contrasts import *
from itertools import product

OBS=("r3","cu32","cu33","v35","v36")
VS=("v35","v36")
SUBSET=("f1","precision","recall","weak_recall")


def audit():
    data={t:view(t)for t in OBS}
    for q in data.values():recompute(q,14)
    aligned(list(data.values()))
    sources=sorted(data["cu33"]["papers"])
    masses={}
    pixels={}
    rows=[];individual=[];tests={};csv=[];extra=[]
    for t in OBS:
        x=data[t]
        g=derive(x["fields"])
        h=x["macro"]
        pixels[t]={k:g[k]for k in SUBSET}
        one=paired(x,data["cu33"])
        rows.append([NAMES_REAL[t],pct(h["f1"]),delta_ci(one),pct(g["f1"]),delta(g["f1"]-derive(data["cu33"]["fields"])["f1"]),
                     pct(g["precision"]),pct(g["recall"]),pct(g["weak_recall"])])
        tests[t]=dict(paper={k:paired(x,data["cu33"],k)for k in SUBSET},
                      initial={k:paired(x,data["r3"],k)for k in SUBSET})
    for i,d in enumerate(sources):
        fs=[u for u in data["cu33"]["fields"]if u["doi"]==d]
        m=sum(r["counts"][3]for r in fs)
        w=sum(r["counts"][5]for r in fs)
        masses[d]=dict(ref=m,weak=w,tiles=sum(f["tiles"]for f in fs),fields=len(fs))
        indiv=[d,m,w,pct(data["cu33"]["papers"][d]["f1"])]
        for t in VS:
            x=tests[t]["paper"]["f1"]
            a=x["by_paper"][d]
            rest=[q for l,q in x["by_paper"].items()if l!=d]
            close(mean(rest),x["loo"][i])
            indiv+=[delta(a),delta(mean(rest))]
            csv.append(dict(model=t,doi=d,delta=a,without_this_paper=mean(rest),**masses[d]))
        individual.append(indiv)
    for t in VS:
        for k in ("f1","precision","recall","weak_recall"):
            u=tests[t]["paper"][k]
            extra.append([NAMES_REAL[t],LABELS[k],pct(u["value"]),delta_ci(u),
                        sum(v>0 for v in u["by_paper"].values()),delta(min(u["loo"])),delta(max(u["loo"]))])
    light=min(masses,key=lambda k:masses[k]["ref"])
    top=max(tests[AUX]["paper"]["f1"]["by_paper"],key=tests[AUX]["paper"]["f1"]["by_paper"].get)
    light_term=tests[AUX]["paper"]["f1"]
    assert top==light
    nref=sum(v["ref"]for v in masses.values())
    weak=sum(v["weak"]for v in masses.values())
    for t in VS:
        assert all(sum(r["counts"][j]for r in data[t]["fields"])==m for j,m in ((3,nref),(5,weak)))
    light_row=[u for u in csv if u["model"]==AUX and u["doi"]==light][0]
    content=["# 어떤 사진이 전체 차이를 좌우했나",
       f"0.4.35의 임시 라벨 결합은 7편 평균에서 0.4.33보다 {delta(light_term['delta'])}점 높았다. 가장 작은 [논문](https://doi.org/{light})의 차이는 {delta(light_row['delta'])}점이었다. 이 출처를 한 번 빼 보면 나머지 여섯 편의 평균 차이는 {delta(light_row['without_this_paper'])}점이다. 최종 판단에는 일곱 편을 모두 사용한다.",
       "아래는 같은 예측 결과를 다른 단위로 합산해 본 사후 진단이다. 이 진단으로 모델, 확률 혼합 비중, 자료 구성, 문턱값과 주 점수를 바꾸지 않았다.",
       "## 7편에 같은 가중치를 줄 때와 화소를 합칠 때",
       f"전체 경계 정답 {nref:,}화소 중 약경계는 {weak:,}화소였다. 가장 작은 출처는 {light_row['ref']}화소로 전체 경계의 {light_row['ref']/nref*100:.2f}%다. 이 논문의 경계는 모두 약경계다. 원래 논문 평균에서는 논문당 {100/7:.2f}%의 가중치를 갖는다.",
       table(["방법","논문 F1","논문 차이 [95%]","전체 화소 F1","화소 차이","화소 정밀도","화소 재현율","화소 약경계"],rows),
       f"원래 주 기준은 각 논문 안에서 적중 수를 합치고 논문별 F1을 평균한다. 전체 화소 기준은 14시야의 수를 먼저 더해 정밀도와 재현율을 계산한다. 이때 0.4.33 대비 임시 라벨 결합은 {delta(pixels['v35']['f1']-pixels['cu33']['f1'])}점, V 보강은 {delta(pixels['v36']['f1']-pixels['cu33']['f1'])}점이다. 화소 수가 많은 출처에 영향력이 쏠리고 이웃 화소는 독립 표본이 아니므로 화소로 신뢰구간을 계산하지 않았다.",
       "## 한 편씩 제외한 경우",
       "변화는 해당 논문 안에서 0.4.33을 뺀 F1 차이다. 제외 평균은 그 논문에 해당하는 시야를 모두 뺀 나머지 6편의 차이다. 약한 선과 약한 선이 많은 논문이 전체 점수에 미친 영향을 함께 읽을 수 있다.",
       table(["논문","경계 px","약경계 px","0.4.33","임시 변화","제외 평균","V 변화","제외 평균"],individual),
       table(["방법","평가","점수","차이 [95%]","개선 논문","제외 최저","제외 최고"],extra,2),
       "임시 라벨 결합은 Hybrid 확률을 25% 섞은 보조 조건이다. Hybrid를 추가한 효과와 임시 라벨을 사용한 효과가 함께 들어간다. 지도와 반지도의 차이는 [같은 구조의 단독 비교](LEARNING.md)에서 확인한다. 일곱 편 중 하나에 민감한 결과를 생산 공정의 안정적인 개선으로 추정하지 않는다.",
       "[시야별 검산](../../../target/cu-study/reports/0.4.37-first.csv) · [한 편씩 제외한 수치](../../../target/cu-study/reports/0.4.37-sensitivity.csv) · [주 판정](PRIMARY.md)"]
    save(HERE/"v37/SENSITIVITY.md",content)
    save_csv(OUT/"reports/0.4.37-sensitivity.csv",csv)
    put(REG/"sensitivity.json",dict(token=sha(LOCK),masses=masses,pixel=pixels,comparisons=tests,rows=csv,
        inputs=signature([Path(__file__).resolve(),HERE/"v37/contrasts.py",REG/"reference.json",IDX/(SINGLE["V"][1]+".json"),IDX/(SINGLE["pseudo"][1]+".json")])))
    print(nref,weak,light,light_row,flush=True)


if __name__=="__main__":audit()
