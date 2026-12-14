"""Separate audit of published rule thresholds for the exploratory refits. Never rerank."""
from pathlib import Path
import sys,os
os.environ["CUDA_VISIBLE_DEVICES"]="-1"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v36.report import *
from v36.refit import LOCATION
from math import isclose

MET=["final_f1","final_weak_recall","unique_f1","instance_f1_50","tiny","merge_excess","split_excess",
     "count_error","size_error","pq","wasserstein_nm"]
HEAD=["경계 F1","약경계","일대일","결정립 F1","초소형","병합","분할","개수 오차","중앙 지름 오차","PQ","분포 거리 nm"]


def main():
    cache=get(LOCATION/"summary.json")
    anchor=get(DEV/"reference.json")
    ref=anchor["summary"]["scores"]
    experiment=[]
    metrics=[]
    verdict={}
    for k in ("E","T"):
        body=[]
        for seed in SEEDS:
            name=key(k,seed)
            run=cache["runs"][name]
            rec=run["fit"]
            checked(rec["inputs"])
            home=LOCATION/name
            assert sha(home/"parameters.json")==rec["sha256"]
            raw=get(home/"dev.json")
            checked(raw["files"])
            rows=raw["rows"]
            assert [r["die"]for r in rows]==[r["die"]for r in anchor["rows"]]
            assert raw["new"]==statistics_for(rows)==run["new"]
            if seed==SEEDS[0]:paired=compare_sim(rows,anchor["rows"],MET)
            values=run["new"]["scores"]
            for q in ("count_error","size_error","instance_f1_50","final_f1"):
                close(values[q],mean(x["metrics"][q]for x in rows))
            close(values["tiny"],sum(x["tiny"]["all"]["hit"] for x in rows)/sum(x["tiny"]["all"]["n"]for x in rows))
            body.append(values)
        avg={metric:mean(v[metric]for v in body)for metric in MET}
        fail=failures(avg,ref,False)
        first=failures(body[0],ref,False)
        verdict[k]=dict(average=avg,first=body[0],paired_first=paired,first_problems=first,average_problems=fail,
           avg_error=measure_error(avg),first_error=measure_error(body[0]))
        for metric,heading in zip(MET,HEAD,strict=True):
            scale=1 if metric=="wasserstein_nm"else 100
            metrics.append([k,heading,fmt(ref[metric],scale=scale),spread([u[metric]for u in body],scale),
               fmt((avg[metric]-ref[metric]),scale=scale),fmt(body[0][metric],scale=scale),interval(paired[metric],scale)])
        experiment.append([k,pct(measure_error(ref)),pct(measure_error(avg)),pct(measure_error(body[0])),issues(fail),issues(first)])
    x=verdict["T"]
    gap=measure_error(ref)-x["avg_error"]
    title=["# 접촉 분류기 재학습과 기존 제품 기준의 차이",
       f"T의 접촉 분류기를 다시 학습하면 세 시드의 개수·중앙 지름 오차 평균이 {pct(x['avg_error'])}%다. 기존 0.4.33의 {pct(measure_error(ref))}%와의 차이는 {pct(gap,3)}%p에 불과하다. 실제 배포 비교처럼 첫 시드를 그대로 쓰면 오차 {pct(x['first_error'])}%로, 기존보다 커진다.",
       "이 표는 보조 실험을 같은 허용 범위에 놓은 진단이다. 주 비교에서 미리 정한 후보와 별개다. 0.4.33은 고정된 기존 한 모델이다. 평균과 첫 시드의 마지막 두 열에는 위반한 항목을 적었다.",
       table(["조건","0.4.33 %","3시드 %","첫 시드 %","평균 판정","첫 시드 판정"],experiment),
       f"첫 시드의 초소형 재현율은 {pct(x['first']['tiny'],3)}%로 기존 {pct(ref['tiny'],3)}%보다 {pct(ref['tiny']-x['first']['tiny'],3)}%p 낮다. 분할도 검수 100개당 {pct(x['first']['split_excess']-ref['split_excess'],3)}개 늘었다. 정해 둔 하락 한도는 1%p, 증가 한도는 0.5개다. 판정은 반올림 전에 했다.",
       "## 검증 결과",table(["출력","지표","기존","재학습 평균 ± SD","평균 차이","첫 시드","첫 시드 차이 [95% 구간]"],metrics,2),
       "모든 차이는 재학습에서 기존 0.4.33을 뺀 값이다. 분포 거리는 nm, 과병합·과분할은 검수 100개당 초과 수, 오차는 절대상대오차 %다. 신뢰구간은 합성 검증 시야 18개 단위 쌍체 복원추출 10,000회다. 시드마다 다른 난수와 이전 가중치를 쓰므로 시야 재표집 구간과 시드 표준편차를 구분한다.",
       "[재학습 자체의 효과](REFIT.md) · [주 비교 결과](RESULTS.md) · [원래 판정 범위](../PROTOCOL.md)"]
    save(HERE/"v36/REFIT-CHECK.md",title)
    put(LOCATION/"guard.json",dict(inputs=signature([Path(__file__).resolve(),LOCATION/"summary.json",DEV/"reference.json"]),values=verdict))
    print("Checked all 6 exploratory contact weights and 108 cases.",experiment,flush=True)

if __name__=="__main__":main()
