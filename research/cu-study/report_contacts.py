"""Decomposition of repeated frozen development maps of the old model."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parent))
from tables import *
from bench import compare_sim
from statistics import fmean

LAB=OUT/"history/contacts"
STAGE={"seeds":"병합 전 초기 구역","rules":"기본 규칙","average":"같은 문턱에서 확률만 평균","B2":"0.4.33 B2"}
QS=("final_f1","unique_f1","instance_f1_50","pq","count_error","size_error","tiny","merge_excess","split_excess")


def main():
    data=get(LAB/"comparison.json")["rows"]
    original={k:get(LAB/(k+".json")) for k in data}
    rows=[]
    folds=[]
    for tag,info in data.items():
        record=original[tag]
        assert record["summaries"]==info
        checked(record["inputs"])
        for key,label in STAGE.items():
            r=info[key]
            h=r["tiny"]["interior"]
            rows.append([record["seed"],label,*[pct(r["scores"][m])for m in QS],f"{h['hit']}/{h['n']}"])
    for key,label in STAGE.items():
        folds.append([label,*[spread([r[key]["scores"][q] for r in data.values()])for q in QS]])
    contrasts={}
    diff=[]
    group=original["linksB"]["rows"]
    for label in ("seeds","rules","average"):
        contrasts[label]=compare_sim(group["B2"],group[label],metrics=QS)
        values=[[delta(d["diff"])+" ["+", ".join(map(delta,d["diff_ci"]))+"]" for k,d in contrasts[label].items() if k in cols]
               for cols in [QS[:5],QS[5:]]]
        diff.append((STAGE[label],values))
    s=["# 0.4.33의 경계 점수와 영역 수가 다르게 움직인 이유",
       "0.4.33에 사용된 합성 개발 18시야와 당시 세 시드의 확률을 재사용했다. 과거에 선택된 B2를 기준으로 병합 단계의 기여를 진단했다. 학습을 다시 하지 않았고, 시험용 시야를 열거나 새로운 문턱을 탐색하지 않았다. 같은 18시야를 반복해 54개 독립 시료로 세지 않는다.",
       "## 왜 두 점수가 다른가",
       "경계마다 2 px 이내에 상대 선이 있는지만 묻는 평가는 한 정답 선에 여러 예측 선이 가까이 붙은 상황에 관대하다. 초기 작은 구역을 모두 따로 두어도 첫 시드에서는 93.09점이었다. 그런데 같은 구역의 일대일 경계 F1은 62.44점이고, 결정립 단위 F1은 8.47점, 개수 절대상대오차 평균은 766.14%다. 최종 병합을 적용하면 경계 F1 93.84, 일대일 89.84, 결정립 F1 66.67점, 개수 오차 9.84%다. 현미경 영상에서 같은 차이가 날지는 확인되지 않았다.",
       "초소형 재현율은 반대로 올라갈 수 있다. 초기 구역을 분리한 채 두면 첫 시드에서 초소형 56.49%를 찾지만 과분할이 많다. 최종 B2에서 24.17%다. 다중 과제의 효과를 확인하려면 같은 후처리로 먼저 비교하고, 각 출력이 가진 이점과 병합이 주는 이점을 구분해야 한다.",
       "## 기존 구현 재사용과 분해",
       "- [GrainLinks](../../tools/grain_links.py)는 원 밝기, 국소 평균과의 차이, 네 방향 차이와 그 절댓값을 입력으로 쓴다. 1·3·6·12화소 간격에서 오른쪽과 아래쪽이 다른 ID일 확률을 학습한다. 간격 사이에 미검수 화소가 있으면 정답에서 제외한다. 네 방향 반전 시 원래 선의 시작점을 다시 맞춰서 합친다. 가까운 이웃은 작은 영역 가중과 약경계 가중을 받는다.",
       "- [현미경 분기](../../tools/grain_cu.py)는 공간 특징을 보고 이 모듈을 쓸지 정한다. 0.4.33 시험에서 공개 14시야는 모두 현미경 경계 결합을 사용했다. 이 표는 번호가 있는 합성 시야에서 인접 화소 경로를 직접 살펴본 것이다. 0.4.32는 기존 R3 결과를 보호하며 인접 화소로 보강했고, 0.4.33의 이 경로는 ROI만 한 덩어리로 시작한다.",
       "- 모두 원래 core 0.05와 singleton 0.36을 사용한다. 인접 변을 삽입한 격자에서 시작점과 유역분할을 얻는다. 첫 행은 [영역 병합](../../tools/cu_affinity.py)을 생략한 초기 구역이다. 두 번째는 고정된 면적별 규칙이다. 세 번째와 마지막은 동일한 면적별 허용식으로, 문턱은 0.4 + 0.4×exp(−작은 쪽 화소 수/3)이다. 세 번째는 다중 간격 경계의 평균만 사용하고, 마지막은 평균과 해당 시드의 33→32→16→1 접촉 분류기 출력을 절반씩 쓴다. 매 단계에서 서로 상대방을 선호하는 인접 구역만 합친다. 합칠 때 접촉 길이와 근거가 갱신되므로 비용의 변화가 이후 경로까지 바꿀 수 있다.",
       "- 세 번째와 마지막의 차이는 같은 크기 문턱에서 분류기를 넣는 효과다. 두 번째와 마지막은 병합 판단식과 문턱이 모두 바뀐다. 큰 변화는 병합 자체의 유무에서 생긴다. 면적에 따라 작은 쪽이 쉽게 흡수되는 현상과 [초소형 재집계](SIZE-AUDIT.md)를 함께 확인한다.",
       "## 검증 결과",
       "경계와 일대일, 개체, PQ는 100점 척도다. 개수와 크기는 시야별 절대상대오차의 평균 %다. 크기는 중앙 ECD를 뜻한다. 초소형은 예전 기준의 검출 %, 병합·분할은 원래 지표의 참조 100개당 초과 건수다. ±는 세 시드 표본 표준편차다."]
    header=["경계","일대일","개체","PQ","개수 오차","크기 오차","초소형","병합","분할"]
    s.extend([table(["조건",*header],folds),table(["시드","조건",*header,"내부 초소형"],rows,left=2),
        "## 첫 시드 B2에서 각 대조군을 뺀 차이","동일 Die 18개를 짝지어 10,000회 복원추출한 95% 구간이다. 개발에 반복 사용한 시야의 변동을 보여 준다. 오차와 병합·분할은 음수일 때 감소한다.",
        table(["대조군",*header[:5]],[[t,*v[0]] for t,v in diff]),table(["대조군",*header[5:]],[[t,*v[1]] for t,v in diff]),
        "이전 세 훈련의 가중치와 연결 확률 캐시의 지문을 대조했다. B2의 모든 시야별 원래 지표가 이전 기록과 일치했다. 첫 시드의 봉인 기록에서도 개수·크기·결정립 F1을 다시 확인했다. 계산은 contact_audit.py와 report_contacts.py, 원자료는 target/cu-study/history/contacts에 있다."])
    put(LAB/"differences.json",contrasts)
    save(HERE/"CONTACTS.md",s)
    print("54 development maps, 216 readouts, 27 paired contrasts")


if __name__=="__main__":main()
