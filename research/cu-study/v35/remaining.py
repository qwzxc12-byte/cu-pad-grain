"""Read-only snapshot. Uses recorded per-method durations and 4-field evaluations, never polls."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from common import *
from v35.composition import AUX,OUT35
from collections import defaultdict,Counter
from statistics import mean
from datetime import timedelta
KST=timezone(timedelta(hours=9))
dt=datetime.fromisoformat


def snapshot():
    now0=datetime.now(timezone.utc)
    jobs=get(AUX/"design.json")["jobs"]
    main=[t for t in jobs if t["source"]=="main"]
    tasks=[t for t in jobs if t["source"]=="extra"]
    evals=[t for t in jobs if t["source"]!="main"]
    assert (len(main),len(tasks),len(evals))==(18,60,72)
    units=defaultdict(list)
    missing=Counter()
    durations=defaultdict(list)
    expected=0
    for t in main:
        r=get(OUT35/"fields"/t["id"]/"summary.json")
        assert r["sim"] is None or not r["sim"]
        units[t["arch"]].append(r["load_s"]+(dt(r["finished"])-dt(r["started"])).total_seconds())
    for t in tasks:
        tag=t["arch"],t["mode"]
        path=AUX/"jobs"/t["id"]/"run.json"
        if path.is_file():
            r=get(path)
            assert r["status"]=="complete" and r["epoch"]==32
            durations[tag].append((dt(r["ended"])-dt(r["started"])).total_seconds())
        else:missing[tag]+=1
    for t in evals:
        path=AUX/"fields"/t["id"]/"summary.json"
        if path.is_file():continue
        expected+=mean(units[t["arch"]])
    history=[]
    for l in read(AUX/"events.jsonl").splitlines():
        try:history.append(json.loads(l))
        except json.JSONDecodeError:break
    last=history[-1]
    print(now0.astimezone(KST).strftime("%m-%d %H:%M KST"))
    print("완료한 학습",len(tasks)-sum(missing.values()),"/ 60, 별도 전체 시야 검증",len(list((AUX/"fields").glob("*/summary.json"))),"/ 72")
    print("마지막 훈련 기록",last["id"],last["event"],last.get("epoch",""),dt(last["at"]).astimezone(KST).strftime("%m-%d %H:%M:%S KST"))
    if (AUX/"summary.json").is_file():
        print("완료한 비교",len(get(AUX/"summary.json")["groups"]),"개, 시드 각 3개")
        return
    if last["event"]=="failed" or any(k not in durations for k in missing):
        print("오류가 있거나 처리 시간 표본이 부족해 예상 시각을 표시하지 않습니다.")
        return
    for k,n in missing.items():
        expected+=mean(durations[k])*n
    if last["event"] not in ("failed","complete"):
        start=next((t for t in reversed(history)if t["id"]==last["id"] and t["event"]=="start"),None)
        if start:
            t=next(j for j in tasks if j["id"]==last["id"])
            expected-=min((now0-dt(start["at"])).total_seconds(),mean(durations[t["arch"],t["mode"]]))
    print("훈련과 4시야 추론의 남은 예상 시간",round(max(0,expected)/60,1),"분")
    print("지금과 같은 속도로 실행을 지속하면",(now0+timedelta(seconds=expected)).astimezone(KST).strftime("%m-%d %H:%M KST"),"전후입니다. 별도 보고·검산은 제외합니다.")
    print("저장된 이력만 읽습니다. 실제 프로세스 상태는 별도로 확인하세요.")


if __name__=="__main__":snapshot()
