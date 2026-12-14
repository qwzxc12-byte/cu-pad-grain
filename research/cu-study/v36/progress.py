"""A single file-based status snapshot. Does not start, monitor, or modify any experiment."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from common import *
from datetime import timedelta
from statistics import mean
from collections import defaultdict,Counter

ROOT36=OUT/"v36"
KST=timezone(timedelta(hours=9))


def report():
    design=get(ROOT36/"design.json")
    order=design["order"]
    limit={f"links-{t}-s{s}":n for t,s,n in order}
    events=[]
    lines=read(ROOT36/"events.jsonl").splitlines()
    for i,l in enumerate(lines):
        try:events.append(json.loads(l))
        except ValueError:
            if i+1!=len(lines):raise
    checkpoints={}
    achieved=defaultdict(int)
    measured=defaultdict(list)
    completed={}
    screens={}
    latest=events[-1]
    for event in events:
        k=event["id"]
        t=k.split("-")[1]
        kind=event["event"]
        if kind=="epoch":
            measured[t].append(event["seconds"])
            achieved[k]=event["epoch"]
        if kind=="resume":achieved[k]=event["epoch"]
        if kind=="checkpoint":checkpoints[k]=event["epoch"]
        if kind=="complete":completed[k]=event["epoch"]
        if kind=="screen":screens[k]=event["epoch"]
    assert all(n<=limit[k]for k,n in achieved.items())and sum(limit.values())==672
    elapsed=sorted(t for v in measured.values()for t in v)
    timestamp=datetime.fromisoformat(latest["at"]).astimezone(KST)
    wall=sum(achieved.values())
    print("합성 선별",len(screens),"/ 8, 본 훈련",len(completed),"/ 24, 전체 회수",wall,"/ 672, 재개 가능한 저장",sum(checkpoints.values()))
    print("최근",timestamp.strftime("%H:%M:%S KST"),latest["id"],latest["event"],latest.get("epoch",""),"훈련 오류",sum(v["event"]=="failed" for v in events))
    if elapsed and wall<672 and latest["event"]!="failed":
        left=sum((target-achieved[key])*mean(measured.get(key.split("-")[1],elapsed))for key,target in limit.items())
        left*=1.012
        print("조건별 평균 초",dict(sorted((t,round(mean(v),2))for t,v in measured.items())))
        print("계속 진행 시 합성 훈련 종료 추정",(timestamp+timedelta(seconds=left)).strftime("%m-%d %H:%M KST"),"남은 분",round(left/60))
    if (ROOT36/"dev").is_dir():
        print("합성 18시야 평가",len(list((ROOT36/"dev").glob("*/summary.json"))))
    rr=ROOT36/"real"
    if rr.exists():
        print("실사 학습 기록",len(list((rr/"jobs").glob("*/run.json"))),"시야 평가",len(list((rr/"fields").glob("*/summary.json"))))

if __name__=="__main__":report()
