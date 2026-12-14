"""Build the architecture report only from completed score ledgers."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from tables import *

D=OUT/"v34"
M=("f1","precision","recall","weak_recall","unique")
def main():
    study=get(D/"summary.json")
    matched=get(D/"matched.json")
    field=get(D/"fields/summary.json")["table"]
    rates=get(D/"rates.json")
    prof=get(D/"profiles/summary.json")["profiles"]
    order=study["ranking"]
    report=study["rows"]
    chosen=order[0]
    fleader=max(order,key=lambda a:field[a]["tuned"]["mean"]["f1"])
    wleader=max(order,key=lambda a:field[a]["tuned"]["mean"]["weak_recall"])
    t=report[chosen]
    quality=t["mean"]["quality"]
    rows={a:[get(D/i/"run.json") for i in report[a]["ids"]] for a in order}
    first={}
    trials=[]
    for a in order:
        results=[get(D/f"{a}-r{lr}-s{SEEDS[0]}/screen.json") for lr in [0,1]]
        first[a]=results
        for q in results:
            common=next(v for v in q["history"][0]["options"] if v["cut"]==.30)
            trials.append([name(a),q["cfg"]["lr"],pct(common["f1"]),fmt(q["dev"]["cut"]),
                           *marks(q["dev"],("f1","precision","weak_recall","unique","quality")),
                           "연장" if rates[a]==results.index(q) else "선별 종료"])
    def parts(a,key):
        e=field[a].get(key)
        if not e:return "—"
        return pct(e["mean"]["f1"])+(" ± "+pct(e["sd"]["f1"]) if e["sd"] is not None else "")
    def times(a,device):
        p=prof[report[a]["ids"][0]][device]
        return [name(a),device,fmt(p["inside_s"]),fmt(p["load_s"]),fmt(p["first_s"],1,1000),
                fmt(p["batch1"]["median"],2,1000),fmt(p["batch4"]["images_per_s"]),
                fmt(p["medium"]["median"],3),fmt(p["watershed"]["median"],3),fmt(p["large"]["median"] if device=="cuda" else None,3),
                fmt(p.get("cuda_mib"),0),fmt(p["peak_rss_mib"],0)]
    runs=[get(f) for f in D.glob("*/run.json")]
    err=[json.loads(s) for s in read(D/"events.jsonl").splitlines() if json.loads(s)["event"]=="failed"]
    body=["# 0.4.34 모델 구조 비교",
          f"개발 타일에서 사전 점수와 제약을 적용한 1순위는 **{name(chosen)}**다. 검증 점수 {pct(quality)}점, 경계 F1 {pct(t['mean']['f1'])}점, 약경계 재현율 {pct(t['mean']['weak_recall'])}%다. 전체 시야에서 타일 기준으로 고른 문턱을 적용했을 때 F1이 가장 높은 구조는 {name(fleader)}({parts(fleader,'tuned')}점), 약경계 재현율이 가장 높은 구조는 {name(wleader)}({pct(field[wleader]['tuned']['mean']['weak_recall'])}%)다. 배포 적합성은 0.4.37에서 별도 판정한다.",
          "### 점수 읽는 법",
          "같은 23편 136개 훈련 타일과 2편 24개 검증 타일을 썼다. 1순위는 2 px F1 50%, 약경계 재현율 25%, 일대일 F1 25%를 반영하고 DS 대비 정밀도 하락 2%p, 일대일 하락 1점 이내를 우선한다. 아래는 검증 자료다. 0.4.33의 회귀 시험과 직접 비교할 수 없다. 단위는 100점 또는 %, ±는 3개 학습 시드의 표본 표준편차다. 검증 논문이 2편이어서 촬영 장비 간 신뢰구간으로 해석하지 않는다.",
          "## 1. 자료와 학습률을 모두 맞춘 비교",
          "모든 구조에서 초기 학습률 0.0006, 32회, 문턱 0.30을 적용했다. 첫 시드로 선별한 뒤 공통률에서 빠지는 ResNet34만 추가로 연장했다. 보충 결과는 선별에 반영하지 않았다.",
          table(["구조","타일 F1","정밀도","재현율","약경계","일대일","전체 시야 F1"],
                ([name(a),*[spread([r["dev"][k] for r in matched["rows"][a]]) for k in M],parts(a,"common")] for a in order)),
          "## 2. 구조별로 같은 수의 설정을 비교한 결과",
          "초기 학습률 2개, 문턱 3개, 첫 시드 8회 이내의 선택이다. 고른 학습률을 유지한 채 3시드로 32회까지 훈련했다. 계산량이 같다는 의미는 아니다.",
          table(["구조","학습률","타일 F1","정밀도","재현율","약경계","일대일","점수","제약"],
                ([name(a),report[a]["rate"],*[spread([r["dev"][k] for r in rows[a]]) for k in (*M,"quality")],
                  "통과" if report[a]["eligible"] else "미달"] for a in order)),
          table(["구조","시드","문턱","타일 F1","정밀도","재현율","약경계","일대일","훈련 초","GPU MiB"],
                ([name(a),q["cfg"]["seed"],q["dev"]["cut"],*marks(q["dev"]),fmt(q["train_seconds"],1),fmt(q["max_mib"],0)] for a in order for q in rows[a])),
          "## 3. 전체 시야와 후처리 영향",
          "직접은 확률 0.50 이상을 세선화했다. 유역분할은 타일에서 고른 문턱을 유지한다. 방향 평균은 첫 시드의 8방향, R3 병합은 첫 시드의 원방향이다. R3 병합기는 원래 DS용으로 학습됐다. 빈칸은 평가하지 않은 조합이다.",
          table(["구조","직접 F1","유역분할 F1","정밀도","재현율","약경계","일대일","방향 평균 F1","R3 병합 F1"],
               ([name(a),parts(a,"raw"),parts(a,"tuned"),*marks(field[a]["tuned"]["mean"],M[1:]),parts(a,"d4"),parts(a,"r3")] for a in order)),
          "## 4. 실행 부담",
          "파라미터 수는 백만 단위다. 저장 크기는 모델과 소량의 메타데이터를 포함한다. 훈련 시간은 세 시드 평균이며 검증·저장·공유 프로세스 초기화를 제외한다. GPU 수치는 학습 중 최대 할당과 예약량이다. 같은 프로세스의 이전 시도 영향 때문에 훈련 작업 집합은 상한이다.",
          table(["구조","파라미터 M","파일 MiB","훈련 초","검증 초","GPU 할당 MiB","GPU 예약 MiB","프로세스 상한 MiB"],
                ([name(a),fmt(report[a]["params"]/1e6),fmt(rows[a][0]["model_bytes"]/2**20),*[fmt(mean(r[k] for r in rows[a]),1) for k in ["train_seconds","validation_seconds"]],
                  *[fmt(max(r[k] for r in rows[a]),0) for k in ["max_mib","max_reserved_mib","process_peak_mib"]]] for a in order)),
          "각 모델은 CPU 2스레드와 GPU에서 새 프로세스로 각각 한 번 읽었다. 초기 시간은 파이썬 스크립트 시작부터 첫 결과 회수까지며 운영체제가 캐시한 파일을 쓸 수 있다. 타일은 192² px, 1장은 7회 중앙값, 묶음은 4장씩 처리한 초당 타일 수다. 512×768은 전처리·전송·결합 포함 3회 중앙값이다. 유역은 이 사진의 후처리다. 2048×3072는 GPU에서 단일 실행했다. 반복 배치한 개발 사진은 성능 측정 전용이다. GPU 및 프로세스 작업 집합은 추론 최대 MiB다.",
          table(["구조","장치","초기 s","로드 s","첫 장 ms","1장 ms","묶음 장/s","512 s","유역 s","2048 s","GPU","메모리"],
                (times(a,d) for a in order for d in ["cpu","cuda"]),2),
          table(["구조","CPU·GPU 최대 확률차","평균 확률차","경계 불일치 px","ID 불일치 px"],
                ([name(a),f"{q['max_abs']:.2e}",f"{q['mean_abs']:.2e}",q["edge_diff"],q["labels_differ"]]
                 for a in order for q in [prof[report[a]["ids"][0]]])),
          "영역 번호는 순서가 달라질 수 있다. 숫자 자체가 달라진 화소와 실제 경계가 바뀐 화소를 구분한다. 가중치가 추가되면 위 파일 크기만큼 필요하고 다른 모델의 실행 라이브러리까지 묶을 경우 크기가 더 늘어난다. 기존 프로그램의 가중치 형식으로 바로 로드할 수 없다. 기존 프로젝트 DS·ResNet34·ConvNeXt 코드를 활용했다. 이번 비교는 무작위 초기화이며 외부 사전학습 가중치를 결합하지 않았다. TorchVision의 BSD 계열 고지와 기존 프로젝트·사진별 권리는 각자 확인해야 한다. 별도 배포 허가를 전제하지 않는다.",
          "## 5. 초벌 선별과 불안정성",
          table(["구조","학습률","0.30 F1","선택 문턱","선택 F1","정밀도","약경계","일대일","점수","주 선정"],trials),
          f"실험 폴더 {len(runs)}개, 32회 완료 {sum(r['epoch']==32 for r in runs)}개, 기록된 프로그램 예외 {len(err)}건이다. 같은 실행의 8회와 32회를 다른 초기화로 세지 않았다. 아래는 어느 한 검증 시점에 F1 30점 미만이었던 기록이다. 학습 도중의 부진과 최종 실패를 구분한다.",
          table(["구조","시드","학습률","회차","당시 F1","마지막 F1"],
               ([name(r["cfg"]["arch"]),r["cfg"]["seed"],r["cfg"]["lr"],q["epoch"],pct(q["options"][0]["f1"]),pct(r["dev"]["f1"])]
                for r in sorted(runs,key=lambda r:r["cfg"]["id"]) for q in r["history"] if q["options"][0]["f1"]<.30)),
          "## 6. 판단 범위",
          "작은 자원에서 같은 전처리로 학습한 축소 구조다. 이 실험에서 저조한 모델이 더 긴 훈련·더 큰 이미지·외부 사전학습에서도 불리하다고 단정할 수 없다. 특히 계층형 어텐션의 초기 4배 해상도 축소와 데이터량의 영향은 분리되지 않는다. 구현 차이, Swin·DINOv2 제외 사유, 제출한 8회 결과의 보관 방식은 [구조 계획](plan.md)과 [전체 시야 검토](field-plan.md)에 남겼다. [자료 확인](../QUALITY.md)과 [사전 채택 기준](../PROTOCOL.md)을 함께 참조한다."]
    save(HERE/"v34/RESULTS.md",body)
    print(chosen,fleader,wleader,len(runs),len(err))


if __name__=="__main__":main()
