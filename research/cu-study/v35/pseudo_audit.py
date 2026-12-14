"""Measure errors of frozen teachers on hidden train-role labels after their students have finished."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from common import *
from tables import *
import numpy as np
from scipy import ndimage as ndi
from collections import defaultdict,Counter

D=OUT/"v35"
R=D/"pseudo"
B=OUT/"hold"
K=get(B/"lock.json")["budget"]
INDICES=get(B/"review.json")["budgets"][K]
IX=get(DATA/"index.json")
SETS=("simple","average","screened")
LABELS={"simple":"한 방향","average":"4방향 평균","screened":"편차 제한"}


def count(out,uncertain,kind,t,v,w):
    top=ndi.maximum_filter(out,size=7)
    pos=(out>=.72)&v
    neg=(out<=.055)&(top<.17)&v
    hard=(out>=.90)&v
    if kind=="screened":
        pos&=uncertain<=.075
        neg&=uncertain<=.025
        hard&=uncertain<=.075
    def near(edge):
        return ndi.binary_dilation(edge,structure=ndi.generate_binary_structure(2,1),iterations=2)
    # Integer Euclidean disk r=2 equals the two-step 4-neighbor structuring element.
    ref=t&v
    nearby=near(ref)
    from_pos=near(pos)
    wanted=(uncertain>=.12)&v
    return dict(valid=int(v.sum()),ref=int(ref.sum()),weak=int((ref&w).sum()),
         positive=int(pos.sum()),negative=int(neg.sum()),false_positive=int((pos&~nearby).sum()),
         high=int(hard.sum()),wrong_high=int((hard&~nearby).sum()),
         weak_found=int((ref&w&from_pos).sum()),missed_neg=int((ref&neg).sum()),
         weak_neg=int((ref&w&neg).sum()),review=int(wanted.sum()),weak_review=int((ref&w&wanted).sum()))


def aggregate(rows):
    c=Counter()
    for v in rows:c.update(v)
    def frac(j,k):return c[j]/c[k] if c[k] else None
    return dict(counts=dict(c),positive=frac("positive","valid"),negative=frac("negative","valid"),
        false=frac("false_positive","positive"),wrong_high=frac("wrong_high","high"),weak_neg=frac("weak_neg","weak"),
        weak_found=frac("weak_found","weak"),review=frac("review","valid"),weak_review=frac("weak_review","weak"))


def evaluate(a,budget):
    parent=f"{a}-supervised-p{budget}-d{K}-s{SEEDS[0]}"
    row=get(D/"jobs"/parent/"run.json")
    trained=get(D/"summary.json")["runs"]
    for mode in ("uncertain","pseudo"):
        test=trained[f"{a}-{mode}-p{budget}-d{K}-s{SEEDS[0]}"]
        assert test["dependency"]==parent and test["epoch"]==32
    matches=[]
    for file in R.glob(parent+"-*.json"):
        card=get(file)
        if card["spec"]["weights"]==row["sha256"] and card["spec"]["version"]==row["cfg"]["inputs"]:matches.append(file)
    file,=matches
    card=get(file)
    names=card["spec"]["input_names"]
    assert sha(file.with_suffix(".npz"))==card["sha"]
    base=set(INDICES[str(budget)]["indices"])
    held=[(i,int(k[6:])) for i,k in enumerate(names) if k.startswith("hidden")]
    assert sorted(j for i,j in held)==sorted(set(range(136))-base)
    assert not {IX["train"][j]["doi"]for j in base}&{IX["train"][j]["doi"] for _,j in held}
    known=np.load(DATA/"train.npy",allow_pickle=False)
    info={k:defaultdict(list) for k in SETS}
    queue=[]
    with np.load(file.with_suffix(".npz"),allow_pickle=False) as z:
        simple,avg,sd=z["simple"],z["mean"],z["sd"]
        for i,j in held:
            _,t,v,w=known[j]>0
            doi=IX["train"][j]["doi"]
            for k in SETS:
                record=count((simple if k=="simple" else avg)[i,0],sd[i,0],k,t,v,w)
                info[k][doi].append(record)
        for i,tile in enumerate(names):
            if not tile.startswith("u"):continue
            label=int(tile[1:])
            assert label in get(B/"lock.json")["unlabeled"]
            priority=sd[i,0]+.25*(1-2*np.abs(.5-avg[i,0]))
            item=IX["unlabeled"][label]
            queue.append(dict(role="unreviewed",tile=tile,field=item["key"],doi=item["doi"],
                         rect=item["xywh"],p95=float(np.percentile(priority,95)),
                         uncertain=float(np.mean(sd[i,0]>=.12))))
    queue.sort(key=lambda r:(-r["p95"],r["tile"]))
    result=dict(arch=a,budget=budget,n_hidden=len(held),queue=queue,inputs=signature([file,file.with_suffix(".npz")]))
    if held:
        result["sets"]={k:dict(overall=aggregate([x for v in d.values() for x in v]),
                                by_doi={doi:aggregate(v) for doi,v in d.items()}) for k,d in info.items()}
    return result


def main():
    results=[evaluate(a,p) for a in ("hybrid","ds") for p in (25,100)]
    assert all(len(r["queue"])==178 for r in results)
    put(D/"pseudo-review.json",dict(teachers=results,script=sha(__file__)))
    rows=[]
    for r in results:
        if r["budget"]!=25:continue
        for k,y in r["sets"].items():
            a=y["overall"]
            c=a["counts"]
            rows.append([name(r["arch"]),LABELS[k],pct(a["positive"]),pct(a["negative"]),pct(a["false"]),
                f'{pct(a["wrong_high"])} ({c["wrong_high"]}/{c["high"]})',pct(a["weak_found"]),pct(a["weak_neg"])])
    save(HERE/"v35/PSEUDO.md",["# 임시 라벨의 오차와 우선 판독",
        "라벨 25%로 따로 훈련한 첫 시드 지도 교사의 예측을 저장했다. 해당 임시 라벨로 훈련한 학생과 비교 조건을 모두 마친 다음, 가렸던 나머지 훈련 타일 102개의 판독 선을 대조했다. 현재 교사의 훈련 논문과 겹치지 않지만 34단계의 구조 선택과 다른 훈련에 쓰인 원본이다. 신규 시험으로 해석하지 않는다.",
        table(["구조","선별","양성 %","음성 %","양성 오표시 %","0.90 이상 오표시 %","약경계 발견 %","약경계에 음성 %"],rows,2),
        "정답 선 2 px 이내가 아닌 양성 표시 비율과 약한 선에서 2 px 안에 선택한 양성 표시가 있는지 확인했다. 밝기 차가 없는 약경계가 강한 음성으로 선택된 비율을 별도로 낸다. 음성 후보가 적어도 약경계가 모두 양성으로 채택된다는 뜻은 아니다. 두 방향의 오류를 모두 확인해야 한다.",
        "한 방향과 편차 제한이 실제 훈련에 들어갔다. 네 방향 평균만의 수치는 진단 전용이다. 자기 예측의 확률은 실제 정답 확률로 보정하지 않았다. 원본 수준의 조건 차이와 높은 확신의 오분류가 남으므로 사람 검수 및 무작위 대조가 필요하다.",
        "임시 라벨은 target/cu-study/v35/pseudo 아래로 분리했다. 미표시 후보 178개의 판독 대기순서는 target/cu-study/v35/pseudo-review.json에 저장했다. 네 방향 편차와 0.5에 가까운 예측이 함께 높은 곳을 우선 제안한다. 정답과 사람 검수 상태를 수정하지 않는다."])
    print("teachers",len(results),"reviewed",len(rows))


if __name__=="__main__":main()
