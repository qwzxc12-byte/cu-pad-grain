"""Korean research summary. Use only measured quantities, and keep post-hoc rankings out of adoption."""
from pathlib import Path
import sys,os
os.environ["CUDA_VISIBLE_DEVICES"]="-1"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37.decision import *
from v37.sim_report import LABEL as SYN_NAMES
from tables import name as architecture


def first_studies():
    record=get(REG/"groups.json")
    gd=record["groups"]
    matched=record["architecture"]["comparisons"]
    group=record["methods"]["families"]
    def avg(k,m="f1"):
        return gd[k]["primary"]["stats"][m]["mean"]
    def diff(k,m="f1"):
        return delta_ci(group[k]["diffs"][m])
    def methods(k,expected):
        key=k+"-p100-d1"
        x=avg(key)
        assert pct(x)==expected,(k,x)
        return pct(x)
    for k,z in [("ds-supervised","60.01"),("ds-ssl","63.61"),("hybrid-supervised","64.57"),("hybrid-ssl","67.65"),
               ("hybrid-teacher","67.78"),("r50-coco","69.21"),("r50-supervised","62.87"),("ds-sim","48.34"),
               ("ds-mixed","58.27"),("ds-lowmix","59.24"),("ds-simfine","62.11"),("hybrid-simfine","66.25"),
               ("hybrid-sim","47.90"),("hybrid-mixed","60.11"),("hybrid-lowmix","61.99"),("r50-cocossl","64.69"),
               ("hybrid-sslteacher","68.68")]:methods(k,z)
    chart=[]
    for k in record["architecture"]["ranking"]["primary"]:
        a=matched[k+"-primary"]["stats"]
        chart.append([architecture(k),pct(matched[k+"-common"]["stats"]["f1"]["mean"]),
               pct(a["f1"]["mean"])+" ± "+pct(a["f1"]["sd"]),pct(a["weak_recall"]["mean"]),delta_ci(matched[k+"-primary"]["relative"])])
    top=max(gd,key=lambda k:avg(k))
    assert top=="hybrid-teacher-p50-d1"
    assert pct(avg("ds-ssl-p10-d1"))=="61.81"and pct(avg("ds-ssl-p25-d1"))=="63.74"
    assert pct(avg("hybrid-ssl-p25-d1"))=="62.45"and pct(avg("hybrid-supervised-p25-d1"))=="65.19"
    assert pct(avg(top))=="70.07"
    assert pct(view("cu31")["macro"]["weak_recall"])=="68.26"
    stress=get(D/"robust/summary.json")
    assert all(row["worst_condition"]=="noise"for row in stress["summary"].values())
    noisy=stress["full"]["cu33"]["noise"]
    clean=stress["full"]["cu33"]["nominal"]
    shortest=min(clean["papers"],key=lambda k:clean["papers"][k]["reference"])
    for t in ("cu33","v36"):
        series=stress["full"][t]
        new,base=series["noise"]["papers"],series["nominal"]["papers"]
        assert new[shortest]["positives"]==0 and new[shortest]["weak_reference"]==91
        assert all(r["f1"]<base[k]["f1"]for k,r in new.items())
    assert pct(noisy["macro"]["weak_recall"])=="23.70" and pct(noisy["macro"]["precision"])=="75.28"
    picture=get(REG/"errors.json")
    checks=picture["total"]["cu33"]
    assert checks["ref"]==39431 and checks["missed"]==6224 and checks["weak_missed"]==4609
    gain=picture["changes"]["cu33-v36"]
    return [
      "## 구조를 바꾸면 나아지는가",
      "### 1. 기존 CNN을 계속 사용해도 되는가",
      "**그렇다.** 기존 회귀 자료에서는 0.4.33이, 새로운 3편에서는 초기 R3가 더 높아 두 CNN 경로를 모두 보존할 근거가 있다. 0.4.33은 현미경 영상을 처리할 때 기존 DS U-Net과 윤곽선 모델의 확률을 55 대 45로 섞고 인접 영역을 판단한다. 7편 경계 F1은 75.78점이다. 동일 자료로 구조만 비교한 별도 실험과는 가중치 이력과 후처리가 다르다. [기존 모델의 구성과 한계](BASELINE.md)",
      "### 2. U-Net 계열의 구조를 바꿔야 하는가",
      "같은 시야를 쓰는 새 단독 학습에서, 공통 설정에서는 소형 U-Net이 63.04점, 같은 학습률 탐색 예산을 준 뒤에는 축소 U-Net++가 69.00점으로 가장 높았다. 구조를 바꾸는 연구는 유용하지만 완성 모델 교체를 뒷받침할 만큼 개선되지는 않았다.",
      table(["0.4.34 구조","공통 F1","동일 탐색 F1","약경계 %","DS 대비 F1 [95%]"],chart),
      "공통 설정은 학습률 0.0006과 문턱 0.30이다. 동일 탐색에서는 모델별로 같은 수의 학습률을 시험하고 검증 자료에서 문턱을 고정했다. ±는 3시드 표본 표준편차다. 대괄호는 같은 7편에서 시드별 차이를 먼저 평균해 얻은 쌍체 95% 구간이다. 여러 비교를 했으므로 근소한 우열에는 추가 검증이 필요하다. [세부 표](v37/ARCHITECTURE.md)",
      "### 3. ConvNeXt가 DS U-Net보다 효과적인가",
      "동일한 탐색 기회에서 ConvNeXt Tiny는 64.09점, DS는 61.07점이었다. 차이는 +3.02점이고 구간은 −1.25~+8.51점이다. 7편만으로 개선 방향이 확실하다고 보기 어렵다. 같은 조건에서 축소 U-Net++와 Attention U-Net도 각각 69.00점, 68.28점이었다.",
      "### 4. Transformer가 실제 Cu 경계에 유리한가",
      "이번에 사용한 축소 SegFormer 계열은 56.55점, 약경계 재현율 36.41%였다. 가장 빠른 경량 후보였지만 선을 놓쳤다. 첫 시드 확률에 기존 R3 병합기를 사용해도 62.78점이다. Swin과 DINOv2 전체를 대표하는 결과로 일반화할 수 없다. [구현·제외 범위](v34/plan.md)",
      "### 5. CNN과 Transformer의 결합은 유리한가",
      "Hybrid는 3시드 평균 65.61점이다. 첫 시드에서 같은 확률에 유역분할을 쓰면 69.70점, R3 영역 쌍 처리를 쓰면 75.61점이었다. **후처리만 바꿔 +5.91점**이라는 차이가 났다. 이 결과는 빠른 경계 모델과 병합기의 조합을 검토할 근거다. 같은 기존 병합기를 단독 DS에 붙였을 때도 60.74점에서 68.11점으로 올랐다.",
      "## 라벨은 어디에 써야 하는가",
      "### 6. 지도학습만으로 충분한가",
      "검수한 실제 경계를 이용한 지도학습을 출발점으로 권한다. 단독 모델에서 라벨 효율을 높이려면 가린 부분 복원과 Mean Teacher를 비교할 가치가 있다. 0.4.35의 100% 라벨 실험에서 ResNet50 U-Net은 무작위 초기화 62.87점, 일반 영상 COCO 가중치 후 지도학습 69.21점, 그 사이에 Cu 복원 단계를 넣으면 64.69점이었다. 일반 사전학습 이득과 구조 자체의 효과를 분리해야 한다.",
      "### 7. 순수 비지도학습은 어디에 쓸 수 있는가",
      "25개 타일의 8가지 직접 분할 중 밝기 K-means가 56.59점이었다. 원본 전체로 확장한 두 조건은 유역분할 53.58점, 밝기 K-means 53.23점이다. 유역분할은 재현율 70.87%에 정밀도 47.35%로 가짜 선이 많았다. 검수할 구역을 제안하는 용도로 한정하고, 사람이 실제로 절약하는 시간은 별도로 측정한다. [비지도 시험](v37/UNSUPERVISED.md)",
      "### 8. 반지도학습으로 실제 사진 점수가 올라갔나",
      f"전체 훈련 라벨을 쓰는 Hybrid에서 지도 64.57점, Mean Teacher 67.78점, 고정 임시 라벨 67.52점이었다. 지도 대비 각각 {diff('hybrid-teacher-p100-d1')}점, {diff('hybrid-pseudo-p100-d1')}점이다. 라벨 50%의 Mean Teacher가 단독 81조건에서 최고 70.07점이었으나 앞선 개발 조건을 통과하지 못했다. 시험 성적만으로 비율을 바꾸지 않는다.",
      "기존 0.4.33과 임시 라벨 Hybrid를 75 대 25로 혼합한 0.4.35 보조 결과는 76.53점이다. 이때 혼합과 기존 후처리의 영향도 들어간다. 25% 교사로 가렸던 훈련 타일 102개를 사후 확인한 결과 Hybrid가 0.90 이상으로 확신한 양성 중 6.81%가 틀렸다. 검수용 임시 제안과 사람 정답을 계속 분리한다. [임시 라벨 오류](v35/PSEUDO.md) · [학습 방식](v37/LEARNING.md)",
      "### 9. Cu 전용 자기지도학습의 효과가 있었나",
      f"DS U-Net에서 훈련 영상을 가리고 복원하도록 먼저 학습한 경우, 100% 라벨의 60.01점이 63.61점으로 바뀌었다. 지도 대비 {diff('ds-ssl-p100-d1')}점이다. Hybrid의 전체 라벨에서는 64.57점에서 67.65점으로 올랐고, 복원 후 교사를 함께 사용하면 68.68점이었다. 반면 25% Hybrid에서는 65.19점에서 62.45점으로 하락했다. 구조·라벨 구성별로 유지 여부가 달라진다.",
      "### 10. 실제 라벨을 얼마나 줄일 수 있나",
      "**실험에서는 136타일 중 14개만 라벨을 사용한 DS 복원 후 지도가 같은 단독 DS의 전체 지도 기준을 유지했다.** 14타일은 3편·11시야다. 경계 F1은 61.81점으로 전체 지도 60.01점보다 +1.80점이었다. 검증 라벨 24개와 훈련 영역에서 가져온 미표시 입력을 계속 사용했고, 완성 모델 75.78점에 도달하지는 못했다.",
      table(["훈련 타일","DS 지도","DS 교사","DS 복원","Hybrid 지도","Hybrid 교사","Hybrid 복원"],
            [[n,*[pct(avg(f"{arch}-{mode}-p{p}-d1"))for arch in ("ds","hybrid")for mode in ("supervised","teacher","ssl")]]
              for p,n in ((10,14),(25,34),(50,68),(75,102),(100,136))]),
      "처음에는 34타일 수준의 여러 독립된 훈련 구성을 비교하는 편이 낫다. 25% DS 복원 후 지도는 5묶음의 개발 자료에서 같은 양의 지도학습보다 15회 중 14회 높았다. 그러나 전체 지도 대비 F1·약경계·정밀도·일대일을 모두 유지한 묶음은 2/5였다. Mean Teacher는 5/5였다. 현장 원본 장수와 작업 시간의 절감률은 미확인이다. [라벨 비교 화면](../../target/cu-study/reports/0.4.37-labels.html) · [묶음별 차이](v35/COMPOSITION.md) · [모든 비율](v37/BUDGET.md)",
      "### 11. 합성 이미지는 얼마나 도움이 되나",
      table(["실사 시험 F1","실사 지도","합성만","합성 25%","합성 50%","합성 → 실사"],
            [[architecture(a),*[pct(avg(f"{a}-{m}-p100-d1"))for m in ("supervised","sim","lowmix","mixed","simfine")]]for a in ("ds","hybrid")]),
      f"DS는 합성에서 먼저 학습하고 실사로 조정할 때 {diff('ds-simfine-p100-d1')}점, Hybrid는 {diff('hybrid-simfine-p100-d1')}점이었다. 합성만 학습하거나 실사 노출을 절반으로 줄인 혼합은 두 구조 모두 떨어졌다. 훈련 타일의 11×11 밝기 표준편차 중앙값은 실사 3.65, 합성 22.95였다. 경계 신호와 질감의 차이가 크고, 합성에는 개체 ID까지 있다. [전이 실험](v35/TRANSFER.md) · [자료 분포](BASELINE.md)",
      "## 어디서 실패하고 무엇을 측정할 수 있나",
      "### 12. 실제 사진에서 가장 큰 제약은 무엇인가",
      f"0.4.33이 놓친 선의 가장 큰 부분은 희미한 경계였다. 전체 정답 선 화소 중 약한 선은 37.22%인데, 놓친 6,224화소 중 4,609화소(74.05%)가 약한 선이다. 14시야 모두에서 놓친 약한 선의 국소 대비 중앙값이 찾은 곳보다 낮았다. V 보강으로 약한 선 {gain['weak_gain']}화소를 새로 찾고 {gain['weak_loss']}화소를 다시 놓쳤으며, 과검출은 {gain['extra_delta']}화소 늘었다. 판독의 불확실성, 장비와 재료 차이, 모델의 한계를 한 원인으로 확정하지 않았다. [실패 원인](v37/ERRORS.md)",
      "다섯 방법 모두 변형 6종 중 가우스 잡음에서 가장 크게 떨어졌다. 8비트 사진에 표준편차 8의 잡음을 더하자 0.4.33의 정밀도는 76.73%에서 75.28%로, 약경계 재현율은 59.20%에서 23.70%로 낮아졌다. 0.4.33과 V 보강 모두 7편 전부에서 F1이 떨어졌다. 검수 선이 91화소인 시야에서는 두 방법 모두 유효 범위에 선을 하나도 찾지 못했다. 실제 장비에서 같은 크기의 손실이 발생할지는 미확인이다. [150개 변형과 원본 비교](../../target/cu-study/reports/0.4.37-stress.html) · [조건별 오차](v37/STABILITY.md)",
      "같은 공개 구리 박막 한 곳에서도 검출기와 처리 경로가 바뀌자 0.4.33이 나눈 구역은 1~2,016개였다. 이 한 시야에는 영상에 정합된 번호 정답이 없어 어느 값이 정확한지는 알 수 없다. 현장에서는 같은 시료의 검출기별 사진과 위치가 맞는 정답을 함께 확보해야 한다. [신호별 비교](../../target/cu-study/reports/0.4.37-camera.html) · [검출기와 처리 경로](v37/CAMERA.md)",
      "### 13. 희미한 경계를 가장 잘 찾는 방법은 무엇인가",
      "기존 7편의 과거 제품 중 0.4.31은 약경계 재현율 68.26%로 가장 높았지만 정밀도가 61.52%로 낮고 F1은 68.39점이었다. 정밀도를 유지하는 것이 중요하다. 0.4.33은 약경계 59.20%와 정밀도 76.73%, 임시 라벨 결합은 60.91%와 76.79%, V 보강은 60.38%와 75.83%였다. 추가 3편에서는 0.4.33의 약경계 재현율이 R3보다 높았지만 정밀도가 크게 떨어졌다. 놓친 경계와 새로 그은 경계를 함께 점검한다. [같은 사진에서 확인](../../target/cu-study/reports/0.4.37.html)"
    ]


def point_row(results,group,tag):
    q=results[tag]["scores"][group]["center"]
    return [NAMES_REAL[tag],*[f"{q[k]['errors']}/{q[k]['n']}"if q[k]["n"]else"—"for k in ("different","weak","same")],
            q["different"]["unknown"]+q["same"]["unknown"]]


def policy_min(values,metric,reverse=False):
    tests=[k for k in values if k not in ("v36","T-second","T-third") and values[k]["scores"][metric] is not None
           and not values[k]["missing"]["count_error"]and not values[k]["missing"]["size_error"]]
    best=(max if reverse else min)(tests,key=lambda k:values[k]["scores"][metric])
    return best,pct(values[best]["scores"][metric])

def fewest(results,which,kind):
    candidates=[]
    for t in METHODS:
        z=results[t]["scores"][which]["center"][kind]
        candidates.append((z["errors"]+z["unknown"],t,z["n"]))
    best=min(m[0]for m in candidates)
    ties=[t for n,t,_ in candidates if n==best]
    return "·".join(NAMES_REAL[t]for t in ties)+f" ({best}/{candidates[0][2]})"


def final_studies(study,run,real):
    sim=study["summaries"]["fresh"]
    b=sim["cu33"]["scores"]
    best_small,val=policy_min(sim,"tiny",True)
    units=[k for k in sim if k not in ("v36","T-second","T-third")and sim[k]["missing"]["count_error"]==0 and sim[k]["missing"]["size_error"]==0]
    pick=lambda k:sim[k]["scores"]
    cost=lambda k:(pick(k)["count_error"]+pick(k)["size_error"])/2
    optimum=min(units,key=cost)
    best_count,x=policy_min(sim,"count_error");best_size,y=policy_min(sim,"size_error")
    bins=("tiny","small","medium","big","huge")
    size=lambda key,band:sim[key]["size"]["bins"][band]
    lead_small=max(units,key=lambda k:size(k,"small")["recall"])
    lead_s=size(lead_small,"small")
    limits=get(OUT/"size-limits.json")["limits_nm"]
    assert [round(k,3)for k in limits]==[36.108,67.454,100.521,203.38]
    for key in units:
        for band in bins:
            cell=size(key,band)
            close(cell["match"]/cell["truth"],cell["recall"])
        close(size(key,"tiny")["recall"],pick(key)["tiny"])
    blocked=study["upper"]["fresh-cu33"]["all"]
    v=study["upper"]["fresh-T-protect"]["all"]
    assert all(study["guard"][s]["routes"]=={"cu_affinities":108}for s in SETS)
    tiny=sim["cu33"]["tiny_audit"]
    assert tiny["all"]["n"]==2167 and tiny["all"]["hit"]==358 and tiny["px4plus"]["n"]==0
    assert sum(tiny[k]["n"]for k in ("interior","edge"))==tiny["all"]["n"]
    focus=real["v35"]["lines"][MAIN]["macro"]
    prior=real["cu33"]["lines"][MAIN]["macro"]
    metrics=run["devices"]
    parity=run["parity"]
    four=("r3","cu32","cu33","v35","v36")
    combos=list(dict.fromkeys(["r3","cu32","cu33","T-protect","T-refit",best_small,best_count,best_size,optimum]))
    size_models=list(dict.fromkeys(["r3","cu32","cu33","T-protect",best_small,lead_small]))
    repeats=["T-protect","T-second","T-third"]
    assert best_small=="T-rules"and lead_small=="cu33"and best_count=="cu33"and best_size=="D-B2"
    tiny_diff=[]
    for test in SETS:
        old,new=[study["summaries"][test][t]["tiny_audit"]for t in ("cu32","cu33")]
        for block in ("all","interior","edge"):assert old[block]["n"]==new[block]["n"]
        gain=[new[block]["hit"]-old[block]["hit"]for block in ("all","interior","edge")]
        assert gain[0]==sum(gain[1:])and gain[1]<0 and gain[0]>0
        tiny_diff.append([NSET[test],*[f"{i:+d}"for i in gain]])
    def rep_score(k):
        return spread([pick(t)[k]for t in repeats])
    px=lambda z: "—" if z is None else pct(z)
    return [
      "### 14. 작은 결정립을 가장 잘 찾는 방법은 무엇인가",
      f"**새 합성 108시야에서 초소형 재현율이 가장 높은 첫 시드 또는 기존 경로는 {SYN_NAMES[best_small]}의 {val}%다.** 지름 36.108 nm 미만 구간이며 0.4.33은 {pct(b['tiny'])}%다. 개수와 중앙 지름을 모두 계산할 수 있는 조건 안에서 비교했다. 이 합성 결과를 실사진의 검출률로 적용할 수 없다.",
      f"새 합성 시험의 초소형은 검수 영역 안에 남은 면적이 모두 1~3화소였다. 0.4.33은 2,167개 중 358개를 찾았다. 외곽의 일부가 잘린 경우가 섞여 있어 내부만 다시 보면 {tiny['interior']['n']:,}개 중 {tiny['interior']['hit']:,}개({pct(tiny['interior']['recall'])}%)였다. 두 화소를 허용한 선 점수가 높아도 작은 결정립의 번호는 놓칠 수 있다.",
      "**세 합성 세트 모두 0.4.32에서 0.4.33으로 바꾸면 전체 초소형 적중 수는 늘고, 내부에서 온전하게 관측한 초소형 적중 수는 줄었다.** 새 시험에서 외곽과 검수 경계에 걸친 파편을 79개 더 맞히고 내부에서는 19개를 덜 맞혔다. 실제 미세 결정립에 대한 개선 여부를 확인하려면 내부와 외곽을 따로 봐야 한다.",
      table(["0.4.32 대비 0.4.33","초소형 적중 증감","내부","외곽"],tiny_diff),
      f"초소형에 가장 민감한 {SYN_NAMES[best_small]}은 개수 오차 {pct(pick(best_small)['count_error'])}%, 중앙 지름 오차 {pct(pick(best_small)['size_error'])}%였다. 둘 다 0.4.33보다 커서 초소형 재현율 하나로 측정 모델을 고르기 어렵다.",
      f"그다음 소형 구간은 등가원지름 약 36.108~67.454 nm다. 소형 재현율 최고는 {SYN_NAMES[lead_small]}의 {pct(lead_s['recall'])}%로 {lead_s['truth']:,}개 중 {lead_s['match']:,}개를 찾았다. 참조 결정립의 크기로 나눠 일대일로 IoU 0.50 이상을 맞힌 비율을 비교했다. 같은 값일 때 한 가지를 대표로 제시했다.",
      table(["결정립별 재현율 %","초소형","소형","중형","대형","초대형"],
             [[SYN_NAMES[k],*[pct(size(k,t)["recall"])for t in bins]]for k in size_models]),
      "크기 구간의 경계는 합성 검증 18장의 4,276개 참조로 정했다. 36.108, 67.454, 100.521, 203.380 nm로 반올림해 표시했다. 검수 영역 경계에 걸친 대상도 포함한다. [크기별 대응 기준](SIZE-STRATA.md)",
      f"0.4.33 연결 경로가 사용된 새 합성 시야에서 초소형 누락 {blocked['miss']:,}개 중 {blocked['impossible']:,}개({pct(blocked['blocked_frac'])}%)는 처음 만들어진 영역들을 어떻게 합쳐도 일대일 대응 문턱에 도달할 수 없었다. T 분리 보강에서는 {pct(v['blocked_frac'])}%였다. 따라서 병합 전 작은 구역을 남기는지 먼저 확인하고, 내부와 외곽에서 잘린 개체를 분리해 검증할 필요가 있다. [초소형 상한](v37/SMALL.md) · [크기별 검산](v37/MEASUREMENT.md)",
      "### 15. 서로 다른 결정립의 과병합을 줄이려면",
      f"기존 119개 분리 점쌍에서 R3의 병합 오류가 14건, 0.4.33은 8건이었다. 약한 선 30쌍은 10건에서 5건으로 줄었다. 추가 주 구역의 분리 대상에서 병합과 미판정을 합해 가장 적었던 조건은 {fewest(real,'main','different')}이다. 모든 후보의 중심 판정에서 합계만 비교해 본 보조 진단이다. 과분할, 불확실한 띠, 개수·크기 오차까지 함께 봐야 한다.",
      "### 16. 같은 결정립의 과분할을 줄이려면",
      f"같은 영역 82쌍의 기존 분할은 R3에서 4건, 0.4.33에서 6건이었다. 추가 구역에서 같은 영역의 분할과 미판정을 합해 가장 적었던 조건은 {fewest(real,'main','same')}이다. 영역을 전부 붙이면 분할 수는 낮아질 수 있다. 내부 띠와 실제 약한 경계를 함께 검수하고 분리 점쌍에서 악화가 없는지 확인한다. 두 방향에 모두 가장 좋은 현장 모델은 미확인이다.",
      table(["기존 201쌍","과병합","약경계 병합","과분할","미판정"],[point_row(real,"history",t)for t in four]),
      table(["추가 168쌍","과병합","약경계 병합","과분할","미판정"],[point_row(real,"main",t)for t in four]),
      "약경계는 분리 대상에 포함된다. 추가 168쌍은 4편의 분리 68쌍, 같은 영역 67쌍, 내부 띠 33쌍이다. 띠 양쪽을 나눈 횟수는 별도로 세고, 미판정은 병합·분할의 분모에 남겼다. 추가 사진의 경계 F1을 계산한 3편과 점쌍의 범위가 달라 R3와 0.4.32의 점쌍 결과도 다르다. 확대 등으로 겹칠 수 있는 37쌍은 주 비교에서 분리했다. [점쌍 406개 직접 확인](../../target/cu-study/reports/0.4.37-pairs.html) · [오류와 미판정](v37/CONTACTS.md)",
      "### 17. 개수와 크기를 측정할 때는 무엇이 가장 정확한가",
      f"새 합성 시험에서 개수 오차의 최솟값은 {SYN_NAMES[best_count]} {x}%, 중앙 지름 오차의 최솟값은 {SYN_NAMES[best_size]} {y}%였다. 두 오차를 같은 비율로 평균해 가장 낮은 값은 {SYN_NAMES[optimum]} {pct(cost(optimum))}%다. 같은 영상에서 둘을 구한 뒤 시야별로 평균했다. 결측 없는 기존 모델과 첫 시드의 보조 조건을 비교했으며 동점일 때 한 가지를 대표로 제시했다. 이 시험에서 가장 낮았던 방법으로 제품 후보를 다시 선택하지 않았다.",
      table(["새 합성 108장","경계 F1","개체 F1","초소형 %","개수 오차 %","D50 오차 %","분포 nm"],
            [[SYN_NAMES[k],*[px(pick(k)[u])for u in ("final_f1","instance_f1_50","tiny","count_error","size_error")],
              fmt(pick(k)["wasserstein_nm"])]for k in combos]),
      f"세 번 학습한 T 분리 보강의 개수 오차는 {rep_score('count_error')}%, 중앙 지름 오차는 {rep_score('size_error')}%였다. 개체 F1은 {rep_score('instance_f1_50')}점이다. 세 번째 시드만 보면 개수 {pct(pick('T-third')['count_error'])}%, 중앙 지름 {pct(pick('T-third')['size_error'])}%로 더 낮다. 첫 시드에서는 개수 오차가 0.4.33보다 높았다. 비교표에는 미리 고른 첫 시드를 유지했다. ±는 세 번의 표본 표준편차다. [세트와 시드별 내역](v37/SYNTHETIC.md)",
      "합성 324장 모두에서 기존 연결 경로가 선택됐다. V 보강은 현미경 경로에서만 작동해 0.4.33의 번호 지도가 그대로 사용됐다. 이 점수는 V가 측정을 개선했다는 근거가 되지 않는다. T 분리 보강은 같은 합성 영상을 대상으로 다중 과제와 초소형 분리를 시험한 별도 후보다.",
      "개체 F1은 IoU 0.50 이상에서 일대일로 연결된 결정립 기준이다. D50은 면적을 같게 한 원의 지름 중앙값, 분포 거리는 개수 가중 1차 Wasserstein 거리다. 개수·D50은 시야별 절대상대오차를 사용한다. 분포와 오차는 작을수록 좋다. [측정 정의](METRICS.md) · [번호와 크기 비교](../../target/cu-study/reports/0.4.37-sim.html)",
      "## 어떤 방식으로 실제 적용할까",
      "### 18. 현재 하드웨어에서 가장 실용적인 모델은 무엇인가",
      "운영 모델을 그대로 두고 R3와 0.4.33을 같은 실제 시료에서 비교하는 편이 적합하다. 0.4.34에서 단독 신호를 512×768 px로 계산할 때 RTX 4050 Laptop에서 소형 Hybrid는 0.095초, DS는 0.720초였다. SegFormer 계열은 더 빨랐으나 약경계 재현율이 낮았다. 전체 경로에는 기존 모델과 영역 병합도 들어가므로 단독 속도를 그대로 적용할 수 없다.",
      table(["전체 현미경 경로","GPU 초","0.4.33 대비","GPU 할당 MiB","프로세스 RAM MiB"],
            [[NAMES_REAL[t],fmt(metrics["cuda"][t]["median"],3),fmt(metrics["cuda"][t]["ratio"],3)+"×",
                fmt(metrics["cuda"][t]["peak"],1),fmt(metrics["cuda"][t]["ram"],1)]for t in ("cu33","v35","v36")]),
      "최종 속도는 GPU만 비교했다. 중단한 CPU 부분 측정은 집계에 넣지 않았다. 검증 4시야를 각 3회 반복했고 같은 입력과 사전 적재한 모델에서 현미경 경로 전체를 측정했다. [3072×2048 처리와 예외 검증](v37/OPERATION.md) · [학습별 시간](v37/RUNS.md)",
      ("앞선 장치 전환 검사에서 정한 출력 허용차를 충족했다."if parity["passed"]else
        f"**GPU만 사용하고 자동으로 CPU로 전환하지 않는다.** 이전에 메모리 부족을 모의해 장치를 바꾸자 전체 출력을 대상으로 한 일치 검사가 실패했다. 거리 보조 출력에서 허용차 0.000100 이상인 값이 {parity['over']}개였고 최대 차이는 {parity['gap']:.9f}였다. V가 실제 분할에 사용하는 경계층의 최대 차이는 {parity['boundary_max']:.9f}였다. [수치 차이와 중단 조건](v37/OPERATION.md)"),
      "### 19. 회사 적용에 필요한 자료는 무엇인가",
      "미사용 로트의 교정된 원본과 사람이 독립적으로 판정한 결정립 ID가 우선이다. 장비와 시료, 정상·저대비·고잡음·고밀도 영역, 동일 위치의 확대본, 촬영 배율과 가로·세로 화소 간격을 보존한다. 훈련 전용 무라벨 원본, 부분 판독, 약한 선, 오인식과 사람 수정 이력을 분리한다. 동일 로트에서 파생된 자료는 한 용도에 둔다.",
      "회사에서 필요한 최소 장수는 미확인이다. 같은 독립 시료로 두 모델을 비교하고, 표본 간 변동에 따라 추가 표본 수를 정한다. 운영본과 새 후보를 나란히 시험한 뒤 기존 공정의 하락과 복구 가능성을 확인한다. [수집·판독 설계](local/field-plan.md) · [오프라인 학습과 검수 순위](local/README.md) · [프로그램 호환과 복구](v37/COMPATIBILITY.md)",
      "### 20. 초기 R3보다 얼마나 올랐나",
      f"기존 7편의 2 px 경계 F1 기준으로 **0.4.33은 +2.99점**, 미리 선정한 V 보강은 +3.07점, 보조 비교인 임시 라벨 결합은 +3.74점이다. 초기 R3 72.79점에 비해 각각 75.78점, 75.87점, 76.53점이다. 가장 높은 관측값도 80점에 3.47점 부족하다. 85점과 90점 초과 목표도 미달했다. 합성 신규 108시야에서 0.4.33의 경계 F1은 {pct(b['final_f1'])}점이었다. 두 시험을 합산하지 않았다.",
      f"새 출처 3편에서 초기 R3는 73.10점, 0.4.33은 {pct(prior['f1'])}점, 임시 라벨 결합은 {pct(focus['f1'])}점이었다. R3 대비 0.4.33의 차이는 −9.96점이다. 놓친 경계가 2,625화소에서 1,881화소로 줄었고, 추가로 그은 선은 3,120화소에서 6,675화소로 늘었다. 검수 영역 전체의 화소 수와 논문별로 평균한 점수는 집계 단위가 다르다. 7편의 회귀 최고값으로 새 공정 성능을 예측하면 안 된다. [목표 달성 여부와 채택 조건](v37/RESULTS.md) · [점수 변화의 불확실성](v37/SENSITIVITY.md)",
      "## 판단을 바꿀 다음 증거",
      "새 시료에서 약한 경계와 내부 구조에 대해 전문가가 독립 판독한 정답을 확보하고, 동일 장비에서 운영 모델과 시험 모델의 과병합·과분할·개수·지름 오차를 짝지어 확인하는 것이 가장 중요하다. 처음 구역을 나누는 시점에서 초소형이 사라지는지도 따로 기록한다. 다음 학습에서는 라벨 수가 적은 DS에 가림 복원을 먼저 적용하고, 같은 초기값·구조에서 일반 지도 및 교사학습을 비교하는 것이 합리적이다.",
      "[전체 목차](README.md) · [공개 문헌](LITERATURE.md) · [평가 설계](PROTOCOL.md) · [재현과 검증 명령](REPLAY.md) · [오프라인 첫 화면](../../target/cu-study/reports/index.html)"]

def report():
    plan,token=locked()
    guard=get(D/"decision.json")
    assert guard["token"]==token and not guard["acceptable"]and not guard["changed_app"]
    checked(guard["inputs"])
    info=get(REVIEW/"assessed.json")
    study=get(SYN/"report.json")
    speed=get(PRACTICE/"summary.json")
    robustness=get(D/"robust/summary.json")
    ledger=get(D/"ledger.json")
    replay=get(REG/"raster-qa/complete.json")
    origins=get(REVIEW/"sources-checked.json")
    for x in (info,study,speed,robustness,ledger,replay,origins):
        assert x["token"]==token
        checked(x["inputs"])
    assert sum(replay["from_maps"].values())==7280 and len(origins["aliased"])==6 and guard["ties_new"]==["r3","cu32"]
    real=info["results"]
    names=("r3","cu32","cu33","v35","v36")
    rs={k:view(k)for k in names}
    high=guard["stable"]
    worst=robustness["summary"][high]
    overview=[]
    for t in names:
        r=rs[t]["macro"]
        w=real[t]["lines"][MAIN]["macro"]
        overview.append([NAMES_REAL[t],pct(r["f1"]),pct(r["weak_recall"]),pct(r["precision"]),delta(r["f1"]-rs["r3"]["macro"]["f1"]),
                       pct(w["f1"]),pct(w["precision"])])
    assert [pct(real[t]["lines"][MAIN]["macro"]["f1"])for t in names]==["73.10","73.10","63.14","61.90","61.08"]
    raw=study["summaries"]["fresh"]["cu33"]["scores"]
    audit=get(SYN/"audit.json")
    assert audit["token"]==token and audit["rows"]==9720 and audit["values"]==145800
    checked(audit["inputs"])
    top=[
        "# Cu Grain 모델과 학습 방식 연구 결과",
        "**기본 모델은 유지한다.** 이전부터 사용한 공개 사진 7편에서 0.4.33은 75.78점으로 초기 R3보다 2.99점 올랐다. 이어서 0.4.35 임시 라벨 결합이 76.53점을 냈다. 반면 처음 비교한 3편에서는 R3가 73.10점, 0.4.33이 63.14점이었다. 장비와 시료를 바꾸어도 일관되게 더 좋은 모델은 확보하지 못했다.",
        "## 결정에 필요한 수치",
        table(["비교","회귀 F1","회귀 약경계 %","회귀 정밀도 %","초기 대비","추가 F1","추가 정밀도 %"],overview),
        "회귀는 7편·14시야·25타일, 추가는 신규 3편·6구역·8타일이다. 출처별 적중 수를 모아 2화소 허용 경계 F1을 낸 뒤 논문을 같은 비중으로 평균했다. 비교는 같은 열에서 한다. 추가 3편의 0.4.32는 6구역 모두 R3 보호 경로를 써서 모든 번호가 같았다. 학습 전부터 쓰던 7편과 추가 자료를 합치지 않았다.",
        "**판독의 한계가 있다.** 기존 7편은 AI가 만든 초안과 검토를 거친 가시 경계다. 새 공개 사진은 추론 전에 Codex가 원본을 보고 경계를 그린 뒤 다시 검토했다. 서로 다른 전문가의 합의나 결정 방위 실측과 일치하는지는 확인하지 못했다. 0.4.33의 R3 대비 차이는 회귀 7편 모두에서 양수이고 추가 3편 모두에서 음수다. 추가 3편만 복원추출한 신뢰구간은 0을 포함할 수 없다. 세 출처가 다른 장비와 공정을 대표한다는 근거로 사용할 수 없다.",
        "임시 라벨 결합은 0.4.33과 반지도 Hybrid를 75 대 25로 섞은 보조 실험이다. V 보강은 현미경 경로에서 새 모델이 더 강하게 잡은 신호의 1/4만 더하는 주 후보다. 둘 다 첫 시드의 결과다. 초기 R3는 0.4.27 배포 모델이다.",
        f"- **회귀 최고 F1**은 임시 라벨 결합 76.53점이다. 0.4.33 대비 +0.75점 [−0.43, +2.55]으로 채택에 필요한 +1점에 못 미쳤다. 검수선 91화소인 한 출처를 한 번 빼면 나머지 6편의 차이는 −0.12점이다. 신규 3편에서는 초기 R3와 0.4.32가 공동 1위였다.",
        f"- **촬영 변형에 대한 안정성**은 시험한 5개 방법에서 최저 경계 F1이 가장 높은 {NAMES_REAL[high]}다. 최저 {pct(worst['worst_f1'])}점, 원래보다 가장 많이 떨어진 폭은 {pct(worst['max_drop'])}점이었다. 같은 7편에 저대비 등 여섯 변화를 준 결과다. 실제 출처를 바꾸는 효과와는 구별한다.",
        f"- **실제 도입 판단**은 현행 운영본을 그대로 두고 초기 R3와 0.4.33을 사내에서 동일 시료로 검증하는 것이다. 새 합성 시험에서 0.4.33은 경계 F1 {pct(raw['final_f1'])}점, 개별 결정립 F1 {pct(raw['instance_f1_50'])}점이었다. 실제 사진의 결정립 개수와 지름 오차는 전체 ID 정답이 없어 미확인이다.",
        "[첫 화면](../../target/cu-study/reports/index.html) · [채택 조건](v37/RESULTS.md) · [출처에 따라 바뀐 순위](v37/SOURCES.md) · [독립 판독 범위](blind/README.md) · [촬영 변화](v37/STABILITY.md)",
        "## 어떻게 비교했나",
        f"0.4.33을 완료하고 별도 폴더에서 0.4.34~36 연구를 진행했다. 공개 훈련 23편·82시야·136타일과 같은 훈련 출처에서 고른 무라벨 178타일, 검증 2편·4시야·24타일을 사용했다. 신경망 가중치 {ledger['total']}개에 선별용과 사전학습용이 포함된다. 영역 분류기 6개는 별도다. 시험 전에 주 후보와 입력 1,650개의 지문을 고정했다.",
        "0.4.37에서 사진용 81개 조건의 세 시드 243개를 비교했다. 같은 확률에 적용한 후처리와 원시 경계까지 포함하면 520개 결과다. 저장된 화소 지도에서 2 px 기준 7,280건, 분할 결과의 1 px 기준 4,172건을 따로 다시 세었다. 실제 사진의 독립 표본 수는 타일 수나 학습 횟수만큼 늘지 않는다. 합성은 720장 훈련, 18장 검증, 회귀 108장씩 두 세트와 고정 후 생성한 108장이다. [자료 점검](QUALITY.md) · [계산량](v37/RUNS.md)"]
    top.append("합성 3세트에서 30가지 경로·시드의 9,720개 시야별 결과를 원래 번호 지도에서 다시 계산했다. 원래 채점 함수를 호출하지 않고 1 px·2 px 경계, 결정립 대응, 개수, 지름, 초소형 적중 등 15개 값씩 총 145,800개를 대조했다. 같은 입력의 구현 검산이며 별도 전문가의 판독이나 별도 시료의 평가를 대신할 수 없다. [독립 계산 절차](REPLAY.md)")
    doc=top+first_studies()+final_studies(study,speed,real)
    assert [int(t.split(".")[0][4:])for t in doc if t.startswith("### ")]==list(range(1,21))
    save(HERE/"RESULTS.md",doc)
    put(D/"answers.json",dict(token=token,inputs=signature([Path(__file__).resolve(),D/"decision.json",REVIEW/"sources-checked.json",
            REG/"raster-qa/complete.json",HERE/"RESULTS.md",HERE/"v37/RESULTS.md"]),count=20,generated=now()))
    print("20 answers verified",sha(HERE/"RESULTS.md"),flush=True)


if __name__=="__main__":report()
