"""One read of local status files. No loop, external request or execution scheduling."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37.registry import *
from collections import Counter,defaultdict
from statistics import median
from datetime import timedelta

KST=timezone(timedelta(hours=9))
dt=datetime.fromisoformat


def status():
    book,token=locked()
    meta=book["regression"]
    path=D/"regression"
    print(datetime.now(KST).strftime("%Y-%m-%d %H:%M KST"))
    history=[]
    for l in read(path/"events.jsonl").splitlines():
        try:history.append(json.loads(l))
        except ValueError:break
    latest=history[-1]
    start={}
    dur={}
    for event in history:
        k=event["id"]
        if event["event"]=="start":start[k]=dt(event["at"])
        if event["event"]=="complete":dur[k]=(dt(event["at"])-start[k]).total_seconds()
    left=[k for k in meta if k not in dur]
    print("실제 사진",len(dur),"/",len(meta),"단계별 완료 수",dict(sorted(Counter(meta[k]["stage"]for k in dur).items())))
    print("최근",dt(latest["at"]).astimezone(KST).strftime("%H:%M:%S"),latest["id"],latest["event"],
          "실패",sum(r["event"]=="failure"for r in history))
    def tag(k):return k.split("-")[0]
    if left and latest["event"]!="failure"and len(dur)>12:
        usual=defaultdict(list)
        for k,seconds in dur.items():
            if seconds>70.:continue
            usual[tag(k)].append(seconds)
        general=median(sum(usual.values(),[]))
        rem=sum(median(usual[tag(k)])if tag(k)in usual else general for k in left)
        print("추론·채점 실측 중앙 초",dict(sorted((k,round(median(v),1))for k,v in usual.items()if v)))
        print("현재 속도에서 실사 243개 시험 종료 예상",(dt(latest["at"])+timedelta(seconds=rem)).astimezone(KST).strftime("%m-%d %H:%M"))
    ctx=D/"contexts"
    if ctx.exists():
        for group,n in [("external",216),("probe",72),*[(k,84)for k in SETTINGS[1:]]]:
            c=len(list((ctx/group).glob("*/*.npz")))
            if c:print(group,c,"/",n)
    if (ctx/"events.jsonl").exists():
        events=[]
        for line in read(ctx/"events.jsonl").splitlines():
            try:events.append(json.loads(line))
            except ValueError:break
        if events:
            e=events[-1]
            print("추가·변형 시야",sum(j["event"]=="complete"for j in events),"/ 60개 묶음",
                e["suite"],e["tag"],e["event"],dt(e["at"]).astimezone(KST).strftime("%H:%M:%S"),
                "실패 기록",sum(i["event"]=="failure"for i in events))
        spans=[]
        for g in SETTINGS[1:]:
            starts=[dt(v["at"])for v in events if v["suite"]==g and v["event"]=="start"and v["tag"]=="cu33"]
            ends=[dt(v["at"])for v in events if v["suite"]==g and v["event"]=="complete"and v["tag"]=="hybrid"]
            if starts and ends:spans.append((ends[-1]-starts[0]).total_seconds())
        if 0<len(spans)<6:
            last=max(dt(i["at"])for i in events if i["event"]=="complete" and i["tag"]=="hybrid"and i["suite"]in SETTINGS[1:])
            finish=last+timedelta(seconds=median(spans)*(6-len(spans)))
            print("촬영 변형 시험 종료 예상",finish.astimezone(KST).strftime("%m-%d %H:%M"))
    for suite in SETS:
        p=D/"synthetic"/suite
        for folder,n in [("base",4),("anchor",108),("arms",1080)]:
            pattern={"base":"*.json","anchor":"*.npz","arms":"*/synthetic-*.npz"}[folder]
            total=len(list((p/folder).glob(pattern)))
            if total:print(suite,folder,total,"/",n)
        if suite=="fresh" and p.exists():
            cases={tag:len(list((p/tag).glob("synthetic-*.npz")))for tag in ("cu33","r3","cu32","cu31")}
            if any(cases.values()):print("기존 모델별 새 합성 추론",cases)
    op=D/"operation"
    if (op/"events.jsonl").exists():
        scope=get(op/"scope.json")if(op/"scope.json").is_file()else None
        if scope:
            assert scope["token"]==token
            if scope["selected"]==["cuda"]:
                print(f"GPU 전용 평가. CPU 측정은 요청에 따라 중단했으며 보존한 {scope['change']['finished_samples']}건은 집계에서 제외")
        for device in scope["selected"]if scope else ("cuda","cpu"):
            for arm in ("cu33","v36","v35"):
                folder=op/device/arm
                if (folder/"summary.json").exists():
                    v=get(folder/"summary.json")
                    print(device,arm,"완료, 중앙 초",round(v["median"],3))
                elif folder.exists():
                    t=[get(q)for q in folder.glob("*/*.json")]
                    print(device,arm,len(t),"/ 12")
            if (op/"large"/device).exists():
                print(device,"3072×2048",len(list((op/"large"/device).glob("*.npz"))),"/ 2")


    if (op/"summary.json").is_file():
        measured=get(op/"summary.json")
        if not measured["parity"]["passed"]:
            print("과거 장치 전환 허용차 시험 실패. 수치와 원인 범위는 v37/OPERATION.md 참조")
    if (D/"decision.json").is_file():
        decision=get(D/"decision.json")
        assert decision["token"]==token
        print("후보 채택"if decision["acceptable"]else"운영 모델 유지","· 기존 프로그램 변경"if decision["changed_app"]else"· 기존 프로그램 보존")
    if (D/"bundle.json").is_file():
        count=get(D/"bundle.json")["files"]
        print(f"보고서 묶음 {count}개 항목 · target/cu-study/reports/index.html")


if __name__=="__main__":status()
