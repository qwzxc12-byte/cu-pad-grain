"""Human-readable baseline report. Standalone comparison without test-driven selection."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parent))
from tables import *
from collections import Counter

def main():
    history=get(OUT/"history/summary.json")
    data=history["records"]
    orig=get(OLD/"summary.json")
    routes=history["routes"]["cu32-route"]
    domain=get(OUT/"domain.json")["groups"]
    sims=orig["original"]["measures"]
    diffs=orig["real"]["measures"]["f1"]["cu33"]["differences"]
    keys=["r3","cu31","cu32","photo","cu33"]
    def reg(k):
        old=data[k+"-final"]["macro"]
        return [name(k),pct(data[k+"-ds-raw"]["macro"]["f1"]),*marks(old,("f1_1","f1","precision","recall","weak_recall","strong_recall","unique")),fmt(old["distance_px"])]
    def pair(k):
        v=diffs[k]
        return [name(k),delta(v["delta"]),*[delta(p) for p in v["interval"]]]
    def props(k):
        r=dict(line_density="경계 화소 비율",weak_fraction="경계 중 약한 비율",mean="평균 밝기",sd="밝기 표준편차",dynamic="밝기 P95−P5",
               local_sd="국소 표준편차",inside_sd="선 밖 국소 편차",inside_residual="선 밖 고주파 잔차",inside_gradient="선 밖 기울기",
               edge_gradient="경계 기울기",weak_gradient="약경계 기울기",strong_gradient="강경계 기울기",gradient_width_px="기울기 폭 px",
               width_measurable="폭 판독률",abs_laplace="절대 라플라시안",intercept_px="가까운 선까지 px",axis_bias="방향 편향",
               junctions_per_kpx="접합부 후보 / 천 px",period8_peak="8 px 주기 비")
        def entry(g):
            v=domain[g]["summary"][k]
            f=100 if k in ("line_density","weak_fraction","width_measurable") else 1
            lo,m,hi=[fmt(x,2,f) for x in v["q"]]
            return f"{m} [{lo}, {hi}] · {v['n']}"
        return [r[k],entry("train"),entry("sim-train"),entry("tune")]
    def metric(k,key):return data[k]["macro"][key]
    def gap(a,b):return delta(metric(a,"f1")-metric(b,"f1"))
    def label(k):return "0.4.32" if k.startswith("cu32") else "0.4.33"
    paths={"cu32-base":"다중 거리 보정 전","cu32-unguarded":"다중 거리 보정, 보호 생략","cu32-final":"보호 포함 제품 경로",
           "cu33-ds-raw":"DS만 세선화","cu33-cn-raw":"국소 경계만 세선화","cu33-mix-raw":"두 확률 결합 후 세선화",
           "cu33-base":"DS + 기존 영역 쌍","cu33-final":"결합 + 영역 쌍"}
    per_paper=orig["real"]["models"]
    counts=Counter(t["route"] for t in routes)
    changes=sum(t["diff_unguarded"] for t in routes if t["route"]=="multiscale")
    wf=sorted(per_paper["cu33"]["papers"],key=lambda x:per_paper["cu33"]["papers"][x]["f1"])
    sec=["# 기존 Cu Grain 성능과 제한 요인",
         "0.4.33 확정 결과를 출발점으로 삼았다. 이 자료는 모델 설계의 배경과 회귀 확인용이다. 0.4.34~36의 후보 선택에는 개발 자료만 쓴다. 원래 시험을 반복한 결과에서 현장 기기의 일반화 성능을 추정하지 않는다.",
         "## 같은 공개 사진에서의 변화",
         "실사진 7편, 14시야, 25개 검수 타일이다. 시야 안의 적중 수를 논문별로 모은 뒤 논문 평균을 냈다. 일대일은 시야 평균이다. 직접은 보관한 DS 확률 0.50 이상을 세선화한 보조 진단이다. 제품 경로는 각 버전이 확정한 최종 ID의 위·왼쪽 경계를 채점했다. 거리는 양방향 최근접 거리의 시야 평균을 논문별로 평균한 px다. F1과 정밀도·재현율은 100점 척도로 표시한다.",
         table(["버전","DS 직접","최종 1px","최종 2px","정밀도","재현율","약경계","강경계","일대일","거리 px"],[reg(k) for k in keys]),
         "0.4.33과 기준의 차이는 같은 논문을 함께 뽑는 10,000회 부트스트랩으로 계산했다. 단위는 점이다. 시야 수가 늘어도 독립 논문이 7편인 점은 그대로다.",
         table(["비교 기준","0.4.33 차이","95% 하한","95% 상한"],[pair(k) for k in keys[:-1]]),
         table(["논문",*[name(k) for k in keys],"약경계 33","정밀도 33"],([doi,*[pct(per_paper[k]["papers"][doi]["f1"]) for k in keys],pct(per_paper["cu33"]["papers"][doi]["weak_recall"]),pct(per_paper["cu33"]["papers"][doi]["precision"])]for doi in wf)),
         f"가장 낮은 논문은 {wf[0]}로 F1 {pct(per_paper['cu33']['papers'][wf[0]]['f1'])}점이다. 초기 R3에서 0.4.33까지는 실제 {delta(diffs['r3']['delta'])}점, 합성 원래 108장에서는 {delta(sims['final_f1']['cu33']['value']-sims['final_f1']['r3']['value'])}점이다. 같은 버전이라도 두 환경은 서로 다른 문제를 담는다.",
         "## 보호와 후처리가 영향을 준 정도",
         table(["버전","계산 경로","2px F1","정밀도","재현율","약경계","일대일"],
               ([label(k),v,*marks(data[k]["macro"])]for k,v in paths.items()),2),
         f"0.4.32는 {counts['reference_texture']}시야에서 질감 기준, {counts['reference_fragmentation']}시야에서 과도한 분할 때문에 별도 기준 모델로 돌아갔다. 나머지 {counts['multiscale']}시야에 다중 거리 보정을 적용했다. 보관 DS와 동일 가중치의 CPU 보정으로 보호를 생략해 재계산하면 최종 대비 F1 {gap('cu32-unguarded','cu32-final')}점이다. 보호가 없으면 검출 선이 늘면서 정밀도가 크게 떨어졌다. 보호가 발동하지 않은 시야도 당시 GPU와 재계산 CPU의 경계가 {changes} px 달라 이 값을 정밀한 단독 인과 효과로 볼 수 없다.",
         f"0.4.33의 14시야는 모두 실사 경로다. DS에 기존 영역 병합만 적용한 경우와 비교하면 국소 경계 결합까지 넣은 최종 F1 차이는 {gap('cu33-final','cu33-base')}점이다. DS와 국소 경계는 각각 0.55와 0.45로 결합된다. 직접 지도는 세선화이고 최종은 영역을 나눈 결과여서 둘의 차이에는 문턱·연결·영역 병합이 함께 포함된다. 0.4.31의 높은 약경계 재현율에도 낮은 정밀도가 따랐다.",
         "## 합성에서 측정 가능한 것",
         table(["모델","2px F1","약경계","ID F1","소형 재현율","병합/100","분할/100","개수 오차 %","중앙 ECD 오차 %"],
              ([name(k),*[pct(sims[s][k]["value"]) for s in ["final_f1","final_weak_recall","instance_f1_50","small","merge_excess","split_excess","count_error","size_error"]]] for k in keys if k!="photo")),
         "기존 108장, 전체 ID 기준, 소형은 합성 검증의 ECD 하위 10% 기준 이하 구간이다. 실사진 전용 보조는 기존 동일 합성 시험 기록이 없어 표에서 분리했다. 0.4.33의 합성 확률 경로는 학습한 화소 연결과 인접 구획 판단을 직접 사용했다. 높은 2 px F1과 달리 소형 결정립 누락은 심각하다. 실제에는 개별 번호 정답이 없어 같은 단위의 검출률·측정오차를 낼 수 없다.",
         "## 학습 영상 분포",
         "아래는 타일 또는 합성 시야 내 요약값의 중앙값 [10, 90백분위]와 계산 가능한 타일 수다. 원본 재사용 때문에 독립 표본 수가 아니다. 실제는 검수 유효 영역, 합성은 유효 ID 화소에서 계산했다. 밝기는 8비트, 비율·판독률은 %, 기울기는 8비트 밝기/px다.",
         table(["특성","실제 훈련","합성 훈련","실제 검증"],[props(k) for k in ["mean","sd","dynamic","local_sd","inside_sd","inside_residual","inside_gradient","line_density","weak_fraction","edge_gradient","weak_gradient","strong_gradient","gradient_width_px","width_measurable","abs_laplace","intercept_px","axis_bias","junctions_per_kpx","period8_peak"]]),
         "국소 편차는 11×11, 선 밖은 경계에서 5 px 초과 떨어진 영역이다. 잔차는 σ 0.85 px 평활과 원본의 차이 절댓값이다. 폭은 국소 명암 기울기의 법선 ±5 px 범위에서 반높이가 양쪽에서 닫힌 부분의 화소 수다. 해상도, 압축, 물리적 경계 폭이 섞이는 참고치다. 방향 편향은 가로·세로 기울기 에너지 차의 절댓값을 합으로 나눈다. 접합부는 한 화소 선에서 이웃 세 개 이상인 지점을 묶은 근사치로 결정학적 삼중점과 다르다. 8 px 주기 비는 8개 위상의 평균 차분 중 최대를 전체 평균으로 나눈 값이다. JPEG 압축 정도를 확정할 수 없다. 약경계의 제작 규칙도 실사와 합성에서 다르다.",
         "## 무엇을 분리해서 해석해야 하나",
         "- 합성은 같은 생성 규칙으로 훈련 720장과 다양한 번호·거리 정답을 확보했다. 새 시드의 재평가는 생성기 안의 재현성에 더 가깝다. 실제는 검수 타일이 136개이고 논문은 23편이다. FIB·SEM의 결정방위 명암, 쌍정 띠, 시료 가공선·기공·인쇄 표식, 축소와 출판 재압축이 섞여 있다. 원래 장비 조건과 화소 크기를 일관되게 복원할 수 없다.",
         "- 짧은 수용 영역, 줄무늬가 긴 시야와 타일 경계 문제는 비교할 가설이다. 5단계 풀링 DS와 병합기는 서로 다른 범위의 문맥을 쓴다. 원본 타일 크기와 전처리, 학습자료, 다중 출력, 병합을 함께 바꾼 제품 간 차이만으로 CNN의 구조적 한계를 판정할 수 없다. 공통 구조 비교는 0.4.34에서, 학습 방식은 0.4.35에서 따로 본다.",
         "- 연결에 필요한 선 한 구간만 비어도 한 쌍이 합쳐지며 내부 띠 하나가 잘리면 개수가 늘 수 있다. 크기·장단축비·원형도와 실제 과병합·과분할 검증에는 원본 좌표, 배율과 완전한 ID 정답이 필요하다. 기존 201쌍은 국소 오류만 확인한다.",
         "[0.4.33 제품 시험](../../docs/0.4.33-검증-결과.md) · [자료 점검](QUALITY.md) · [원래 판정 기준](PROTOCOL.md)"]
    save(HERE/"BASELINE.md",sec)


if __name__=="__main__":main()
