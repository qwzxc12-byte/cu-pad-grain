"""Confirm the declared first-seed product effect separately from pooled training repeats."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37.contrasts import *
from collections import Counter


def paper_rows(base,trial,initial):
    result=[]
    for doi,x in sorted(trial["papers"].items()):
        b=base["papers"][doi]
        q=initial["papers"][doi]
        active=[t for t in trial["fields"]if t["doi"]==doi]
        result.append([f"[{doi}](https://doi.org/{doi})",len(active),sum(v["tiles"]for v in active),pct(q["f1"]),pct(b["f1"]),pct(x["f1"]),
            delta(x["f1"]-b["f1"]),delta(x["precision"]-b["precision"]),delta(x["weak_recall"]-b["weak_recall"])if x["weak_recall"]is not None else "—"])
    return result


def main():
    book,token=locked()
    refs=old()
    rep=[view(CANDIDATE,s)for s in SEEDS]
    basic=[view("V",s)for s in SEEDS]
    x=rep[0]
    b=refs["cu33"]
    for report in [*refs.values(),*rep,*basic]:
        recompute(report,14)
    aligned([*refs.values(),*rep,*basic])
    pairs=pairset(x,b)
    vsr3=pairset(x,refs["r3"])
    base_r3=pairset(b,refs["r3"])
    avg=pairset(rep,b)
    fields=Counter(d["doi"]for d in x["fields"])
    assert len(fields)==7 and len(rep)==3
    flags=dict(f1=pairs["f1"]["delta"]>=FORMULA["min_f1"],weak=pairs["weak_recall"]["delta"]>=0,
               precision=pairs["precision"]["delta"]>=-FORMULA["precision"],unique=pairs["unique"]["delta"]>=-FORMULA["unique"])
    keys=("f1","precision","recall","weak_recall","strong_recall","unique","f1_1","distance_px","p95_distance_px")
    rows=[]
    for key in keys:
        p=pairs[key]
        rows.append([LABELS[key],*[display(z["macro"][key],key)for z in (refs["r3"],b,x)],delta_ci(p,key),
                     delta_ci(vsr3[key],key),p["used"]])
    allrows=[]
    for name,v in [*refs.items(),*[(f"V 단독 · {s}",d)for s,d in zip(SEEDS,basic)],*[(f"V 보강 · {s}",d)for s,d in zip(SEEDS,rep)]]:
        allrows.append([NAMES_REAL.get(name,name),*[display(v["macro"][k],k)for k in keys]])
    out=[]
    for i,field in enumerate(x["fields"]):
        prior=b["fields"][i]
        record=dict(key=field["key"],doi=field["doi"],tiles=field["tiles"],valid=field["counts"][6],ref_px=field["counts"][3],
                    weak_px=field["counts"][5],r3=refs["r3"]["fields"][i]["f1"],baseline=prior["f1"],candidate=field["f1"],
                    delta=field["f1"]-prior["f1"],delta_p=field["precision"]-prior["precision"],
                    delta_weak=field["weak_recall"]-prior["weak_recall"] if field["weak_recall"]is not None else None)
        for k in MET:
            record["new_"+k]=field.get(k)if k!="strong_recall"else derive([field])[k]
        out.append(record)
    save_csv(OUT/"reports/0.4.37-first.csv",out)
    lead=pairs["f1"]
    up=sum(y>0 for y in lead["by_paper"].values())
    hi=max(lead["by_paper"],key=lead["by_paper"].get)
    lo=min(lead["by_paper"],key=lead["by_paper"].get)
    test="회귀 경계 기준을 모두 만족했다."if all(flags.values())else"정해 둔 회귀 채택 기준에 미달했다. 0.4.33을 유지한다."
    lines=["# 실제 사진 7편에서 확인한 주 결과",
         f"**{test}** V 보강의 첫 시드에서 2 px 경계 F1은 {pct(x['macro']['f1'])}점이다. 초기 R3 대비 {delta(vsr3['f1']['delta'])}점, 기존 0.4.33 대비 {delta(lead['delta'])}점이다. 7편 중 {up}편에서 기존보다 높았다. 반올림 전 점수로 차이를 계산했다. 약경계 재현율은 {delta(pairs['weak_recall']['delta'])}%p, 정밀도는 {delta(pairs['precision']['delta'])}%p 변했다.",
         "## 같은 7편·14시야·25타일",
         "초기부터 확인한 공개 사진의 회귀 비교다. 0.4.33의 실사 확률에 전체 라벨로 학습한 Hybrid V가 더 크게 예측한 양의 차이 중 1/4을 보태고 기존 영역 쌍 병합을 사용했다. V의 보조 목표는 거리, 선 구간, 예상 오차 및 약한 선 분류다. 이전 규칙에 따라 이 14시야는 모두 현미경 경로였다. 이 중 어떤 이미지도 후속 243개 모델의 학습이나 선택 문턱 결정에 쓰지 않았다.",
         table(["지표","R3","0.4.33","V 보강","0.4.33 대비 [95%]","R3 대비 [95%]","유효 논문"],rows),
         "F1은 100점, 재현율과 정밀도는 %, 위치 오차는 px다. 백분위 거리는 시야별 두 방향 거리의 95백분위수를 먼저 구하고 시야와 논문 순서로 평균한다. 강한 경계가 없는 논문은 해당 비율을 구할 수 없어 유효 논문 수를 따로 적었다. 다른 지표의 분모는 그대로다.",
         "## 출처별 차이",
         table(["논문","시야","타일","R3","0.4.33","V 보강","ΔF1","Δ정밀도","Δ약경계"],paper_rows(b,x,refs["r3"])),
         f"가장 많이 오른 [논문](https://doi.org/{hi})은 {delta(lead['by_paper'][hi])}점, 가장 낮아진 [논문](https://doi.org/{lo})은 {delta(lead['by_paper'][lo])}점이었다. 한 논문씩 뺀 6편 평균의 차이는 {delta(min(lead['loo']))}~{delta(max(lead['loo']))}점이다. 출처가 바뀌면 순서도 달라질 수 있다.",
         "## 이전 버전과 난수별 결과",
         table(["조건",*[LABELS[k]for k in keys]],allrows),
         table(["지표","V 보강 3시드","0.4.33 대비 [95%]"],[
           [LABELS[k],spread([v["macro"][k]for v in rep],1 if k.endswith("_px")else 100),delta_ci(avg[k],k)]for k in keys]),
         "세 시드의 ±는 표본 표준편차다. 신뢰구간은 논문을 같은 순서로 10,000번 복원추출했다. 첫 시드는 제품 후보로 미리 지정했고 세 시드 평균을 만들 때는 같은 논문에서 시드 평균을 먼저 구했다. 기기와 공정이 달라지는 효과나 단일 판독의 편향은 이 구간에 포함되지 않는다. 동일 논문에서 나온 여러 타일을 독립적인 실험으로 세지 않았다.",
         f"이전 0.4.33의 초기 R3 대비 향상은 {delta_ci(base_r3['f1'])}점이다. 과거 문서와 점추정치는 같지만 재표집 난수가 달라 구간 끝이 조금 다르다. 이번 단계는 370041, 기존 보고서는 20261213을 사용했다.",
         "[시야별 점수와 검수 범위](../../../target/cu-study/reports/0.4.37-first.csv) · [사전 계획](plan.md) · [기존 결과](../BASELINE.md)"]
    save(HERE/"v37/PRIMARY.md",lines)
    put(REG/"primary.json",dict(token=token,flags=flags,first=pairs,first_vs_r3=vsr3,cu33_vs_r3=base_r3,repeat=avg,
          seed_summary=describe_group(rep),source=signature([Path(__file__).resolve(),HERE/"v37/contrasts.py",REG/"reference.json",
                               *[IDX/f"photo-V-s{s}.json"for s in SEEDS]])))
    print(flags,delta_ci(lead),delta_ci(avg["f1"]))

if __name__=="__main__":main()
