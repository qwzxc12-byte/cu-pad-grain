"""One read of existing 35 records. Never starts work, polls, schedules, or opens a test label."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from common import *
from collections import Counter
from statistics import median,mean
from datetime import timedelta

D=OUT/"v35"
SEED_KEY=("ds","hybrid")
METHODS=("supervised","teacher","ssl")


def status():
    j=D/"jobs"
    rows={p.parent.name:get(p)for p in j.glob("*/run.json")}
    finished=[r for r in rows.values() if r['epoch']==32]
    core=[r for r in finished if r["cfg"]["arch"]in SEED_KEY and r["cfg"]["mode"]in METHODS and r["cfg"]["draw"]==1]
    base=[r for r in finished if r["cfg"]["mode"]in ("mask","coco-mask")]
    parts=Counter(r["cfg"]["seed"] for r in core)
    print("0.4.35",datetime.now(timezone(timedelta(hours=9))).strftime("%Y-%m-%d %H:%M KST"))
    print("32회 학습과 사전학습",len(finished),"/ 233, 그중 복원",len(base),"/ 18, 주 비교",len(core),"/ 90",dict(sorted(parts.items())))
    print("8회 선별",len(list(j.glob("*/screen.json"))),"/ 29, 종료한 블록",sorted(int(p.stem.split('-')[-1]) for p in D.glob("stage-*.json")))
    print("8회 기록 중 8개는 32회 비교에 이어서 사용한다. 블록별 공통 사전학습은 한 번만 센다.")
    events=D/"events.jsonl"
    if events.is_file():
        lines=read(events).splitlines()
        history=[]
        for i,l in enumerate(lines):
            try:history.append(json.loads(l))
            except ValueError:
                if i!=len(lines)-1:raise
        if history:
            ev=history[-1]
            print("마지막 이벤트",ev["at"],ev["id"],ev["event"],ev.get("epoch",""))
            print("훈련 함수가 남긴 오류",sum(x["event"]=="failed" for x in history),"건. 집계 오류는 별도 로그를 확인한다.")
    median_s={}
    for mode in METHODS:
        t=[r["train_seconds"] for r in core if r["cfg"]["mode"]==mode]
        if t:median_s[mode]=round(median(t),1)
    print("주 비교 1건의 학습 시간 중앙값(초)",median_s)
    print("같은 시드의 세 방법이 모두 끝난 조건만 비교한다. 각 열은 타일 F1 / 약경계 %다.")
    print("모델 라벨 시드수  지도   교사   복원")
    for a in SEED_KEY:
        for p in (10,25,50,75,100):
            keys=[[f"{a}-{m}-p{p}-d1-s{s}"for m in METHODS]for s in SEEDS]
            complete=[k for k in keys if all(name in rows and rows[name]["epoch"]==32 for name in k)]
            if complete:
                print(a,p,len(complete),*[" / ".join(f"{100*mean(rows[k[j]]['dev'][metric]for k in complete):.2f}"for metric in ('f1','weak_recall'))for j in range(3)],sep="   ")
    if (D/"summary.json").is_file():
        record=get(D/"summary.json")
        assert len(record["runs"])==len(rows)==254 and len(finished)==233
        print("훈련 비교 집계",len(record["groups"]),"묶음")
    print("전체 시야 개발 평가 저장 수",len(list((D/"fields").glob("*/summary.json"))))


if __name__=="__main__":status()
