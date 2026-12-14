"""Synthetic development results, score-level and paired checks. Never opens final results."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v36.development import *
from tables import *
from diagnose_size import bands_table,measure_table,paired_tiny,csv_export

OUTREP=OUT/"reports"
TITLES={"A-wall":"A 경계","B-wall":"B 경계와 내부","C-wall":"C 경계와 거리","D-wall":"D 경계와 연결",
        "E-wall":"E 경계·거리·연결","G-wall":"G 예상 오류 추가","W-wall":"W 연장","T-wall":"T 초소형 추가",
        "D-B2":"D + 병합","E-B2":"F 학습 병합","G-B2":"G 예상 오류","W-B2":"W 추가 학습","T-B2":"T 초소형",
        "T-protect":"T 분리 보강","T-blend":"T와 기존 평균","G-blend":"G와 기존 평균",
        "cu33":"0.4.33"}
TITLES.update({t+"-rules":t+" 규칙 병합"for t in LINK})
ISSUE={"final_f1":"경계","merge_excess":"병합","split_excess":"분할","count_error":"개수",
       "size_error":"지름","tiny":"초소형","missing":"결측"}
COLUMNS=["final_f1","final_weak_recall","unique_f1","instance_f1_50","pq","count_error","size_error","tiny","interior","edge","merge_excess","split_excess"]
HD=["분할 방법","경계","약경계","일대일","개체","PQ","개수 오차","중앙 오차","초소형","내부","외곽","병합","분할"]
PAIRS=[("A-wall",k+"-wall")for k in ("B","C","D","E","G")]+[
        ("D-rules","E-rules"),("E-rules","E-B2"),("D-B2","E-B2"),("E-B2","G-B2"),("W-B2","T-B2"),("T-B2","T-protect")]


def full(tag):
    if tag=="cu33":return get(DEV/"reference.json")["summary"]
    a,c=tag.split("-")
    return get(DEV/key(a,SEEDS[0])/"summary.json")["summaries"][c]


def field_rows(label):
    if label=="cu33":return get(DEV/"reference.json")["rows"]
    a,c=label.split("-")
    return rows(DEV/key(a,SEEDS[0]),c,18)


def anchor_row(doc):
    anchor=doc["anchor"]
    return dict(anchor["scores"],**{q:anchor["tiny_audit"][q]["recall"]for q in ("interior","edge")})


def row(doc,label):
    return [TITLES[label],*[pct(x)for x in
        ((anchor_row(doc)if label=="cu33"else doc["groups"][label]["mean"])[k]for k in COLUMNS)]]


def details_table(doc,tags):
    return table(HD,[row(doc,label)for label in tags])


def issues(x):
    return "·".join(ISSUE[q]for q in x)if x else "충족"


def interval(q,scale=100):
    return "—" if q["diff"]is None else f"{q['diff']*scale:+.2f} [{q['diff_ci'][0]*scale:+.2f}, {q['diff_ci'][1]*scale:+.2f}]"


def check_data():
    d=get(DEV/"summary.json")
    checked(d["inputs"])
    jobs=get(BASE/"trained.json")["records"]
    assert len(jobs)==24
    regs=[]
    trace=[]
    risk_rows=[]
    for name,rec in sorted(jobs.items()):
        folder=BASE/"jobs"/name
        cfg=rec["cfg"]
        assert sha(folder/"model.pt")==rec["sha256"] and get(folder/"run.json")==rec
        assert rec["status"]=="complete"and len(rec["history"])==rec["epoch"]//4
        assert rec["epoch"]==cfg["epochs"] and len(rec["loss"])==rec["epoch"]
        assert rec["epoch"]==(16 if cfg["arch"]in WARM else 32)
        close(rec["train_seconds"],sum(x["seconds"] for x in rec["loss"]))
        stat=get(DEV/name/"summary.json")
        assert stat["spec"]["model"]==rec["sha256"]and stat["spec"]["token"]==d["token"]
        checked(stat["files"])
        region=stat["summaries"]
        group=cfg["arch"]
        regs.append(dict(id=name,arm=group,seed=cfg["seed"],trained=rec["epoch"],lr=cfg["lr"],warm_parent=cfg["parent"],
                parameters=rec["params"],size=rec["model_bytes"],sha256=rec["sha256"],started=rec["started"],ended=rec["ended"],
                seconds=rec["train_seconds"],val_seconds=rec["validation_seconds"],mib=rec["max_mib"],rss_mib=rec["process_peak_mib"],
                model_load_s=stat["load_s"],infer_mib=stat["gpu_mib"],test_status="v37 separate"))
        for k,record in region.items():
            gg=d["groups"][group+"-"+k]
            i=SEEDS.index(cfg["seed"])
            h=gg["seeds"][i]
            for m in CORE_METRICS:close(h[m],record["scores"][m])
            for b in ("interior","edge"):close(h[b],record["tiny_audit"][b]["recall"])
            r=rows(DEV/name,k,18)
            for measure in ("count_error","size_error","instance_f1_50","final_f1"):
                close(h[measure],mean(t["metrics"][measure] for t in r))
            close(h["tiny"],sum(t["tiny"]["all"]["hit"]for t in r)/sum(t["tiny"]["all"]["n"]for t in r))
            trace.append(dict(id=name,variant=k,arm=group,seed=cfg["seed"],full_s=median(stat["elapsed"][k]),**record["scores"],
                             interior=h["interior"],edge=h["edge"]))
        for t,values in stat["risk"].items():
            risk_rows.append(dict(id=name,arm=group,seed=cfg["seed"],mode=t,**values))
    assert len(regs)==24 and len(trace)==59
    for k,record in d["groups"].items():
        v=record["seeds"]
        for m in CORE_METRICS:
            vals=[s[m]for s in v if s[m]is not None]
            if vals:close(mean(vals),record["mean"][m])
            if len(vals)>1:close(stdev(vals),record["sd"][m])
    original=d["selection"]
    assert decision(d["groups"],d["anchor"])==original
    save_csv(OUTREP/"0.4.36-training.csv",regs)
    save_csv(OUTREP/"0.4.36-sim-dev.csv",trace)
    save_csv(OUTREP/"0.4.36-risk.csv",risk_rows)
    return d,regs,risk_rows


def report():
    d,regs,risk=check_data()
    groups=d["groups"]
    select=d["selection"]
    winner=select["challenger"]
    name=TITLES[winner]
    a=anchor_row(d)
    x=groups[winner]["mean"]
    y=groups[winner]["seeds"][0]
    primary=select["chosen"]=="cu33"
    top=sorted(MAIN,key=lambda k:measure_error(groups[k]["mean"]))[0]
    tiny=max(MAIN,key=lambda k:groups[k]["mean"]["interior"])
    note="0.4.33 합성 경로를 유지한다." if primary else f"{name}을 합성 경로의 후속 시험 후보로 고정한다. 배포는 보류한다."
    intro=[f"# 0.4.36 · 경계에서 개별 결정립까지",
        f"**{note}** 채택 기준으로 확인할 연구 대조는 {name}이다. 기존 0.4.33의 개수·중앙 지름 오차 평균은 {pct(measure_error(a))}%, 연구 대조는 세 시드 평균 {pct(measure_error(x))}%, 첫 시드 {pct(measure_error(y))}%였다. 세 시드 평균에서 미달한 지표는 {issues(groups[winner]['violations'])}, 첫 시드는 {issues(groups[winner]['first_violations'])}이다.",
        f"단일 연결망과 고정 학습 병합을 사용한 여섯 조건 중 평균 측정 오차가 가장 낮은 것은 {TITLES[top]}({pct(measure_error(groups[top]['mean']))}%)다. 초소형 중 내부에 있는 결정립을 가장 많이 맞춘 것은 {TITLES[tiny]}({pct(groups[tiny]['mean']['interior'])}%)다. 각각 다른 기준으로 순서를 매긴 값이다. 실제 시료에서 이 선택이 그대로 유효한지는 확인되지 않았다.",
        "훈련용 합성 720시야와 별도 합성 검증 18시야다. 24개 가중치, 59개 모델·후처리·시드 조합의 1,062건을 계산했다. 같은 시야를 반복해 표본 수를 늘리지 않았다. 아래 시야는 모델 선정용이어서 알려진 108장 회귀 시험, 새 108장 또는 실제 사진의 성능으로 쓰지 않는다.",
        "## 훈련 목표만 바꾸면",
        "A~G의 같은 공유망을 무작위로 초기화하고 세 번씩 학습했다. 경계 출력만 같은 0.30 문턱의 유역분할에 넣었다. F는 E에 적용한 별도 병합이므로 이 표에는 같은 E를 다시 싣지 않는다. 경계가 2화소 허용 F1, 개체가 IoU 0.50에서 결정립 F1이다. 개수·중앙 오차는 유효 시야의 결정립 수와 중앙 등가원지름(ECD)에 대한 절대상대오차의 시야 평균이다.",
        details_table(d,["cu33","A-wall","B-wall","C-wall","D-wall","E-wall","G-wall","W-wall","T-wall"]),
        "열별 단위는 경계·일대일·개체·PQ가 100점, 약경계와 초소형 세 열은 재현율 %, 두 오차는 %, 병합·분할은 검수 결정립 100개당 초과 수다. 0.4.33은 기존 첫 시드 최종 결과다. W와 T는 연장 학습 비교로 따로 해석한다.",
        "## 연결과 병합을 추가하면",
        "초기 구역을 잇는 규칙과 기존 0.4.33의 접촉 분류기 B2를 같은 연결 점수에 각각 적용했다. E의 B2 결과가 F다. G는 경계 예상 오차를 추가 학습한다. W와 T는 0.4.33의 시드별 이전 가중치에서 각각 16회 더 학습한다. T는 초소형 확률도 학습하고 T 분리 보강은 그 값을 추론에도 쓴다. 두 망을 평균한 맨 아래 두 행은 첫 시드 하나뿐이다.",
        details_table(d,["cu33",*[f"{t}-{k}" for t in LINK for k in ("rules","B2")],"T-protect",*SUPP])]
    contrasts={}
    paired_lines=[]
    safety=[]
    select_cols=["instance_f1_50","count_error","size_error","tiny"]
    for u,v in PAIRS:
        change=compare_sim(field_rows(v),field_rows(u))
        contrasts[v+" vs "+u]=change
        paired_lines.append([TITLES[u]+" → "+TITLES[v],*[interval(change[k])for k in select_cols]])
    for k in select["order"]:
        b=groups[k]
        safety.append([TITLES[k],pct(measure_error(b["mean"])),pct(measure_error(b["seeds"][0])),
            *[spread([v[k0]for v in b["seeds"]])for k0 in select_cols],issues(b["violations"]),issues(b["first_violations"])])
    head=["결정립 F1","개수 오차","중앙 오차","초소형 재현율"]
    intro+=["## 어떤 차이가 있었나",
        "아래는 첫 시드에서만 계산한 같은 18시야의 쌍체 차이다. 화살표 뒤에서 앞을 뺀 점수와 %p다. 대괄호는 시야 단위 복원추출 10,000회의 95% 백분위 구간이다. 초소형은 다시 뽑은 적중 수와 참조 수를 합쳐 나눈다. 여러 지표를 함께 살핀 탐색 결과로, 학습 난수의 불확실성을 포함하지 않는다.",
        table(["단일 변화 또는 보조 비교",*head],paired_lines),
        "## 실사용 후보 판정",
        "왼쪽 두 열은 개수 오차와 중앙 지름 오차의 산술평균이다. 나머지는 세 시드의 평균과 표본 표준편차다. 표 마지막 두 열에는 만족하지 못한 기준만 적었다. 이 표와 다른 상충관계가 있어도 시험에서 다시 고르지 않는다.",
        table(["방법","오차 평균","첫 시드",*head,"평균 미달","첫 시드 미달"],safety)]
    show=groups[winner]["vs33"]
    lines=[]
    for k,title in zip(COLUMNS[:-4]+["merge_excess","split_excess","wasserstein_nm","err_d10_nm","err_d90_nm"],
                    ["경계","약경계","일대일","개체","PQ","개수 오차","중앙 오차","초소형","병합","분할","분포 거리 nm","D10 오차","D90 오차"],strict=True):
        q=show[k]
        scale=1 if k=="wasserstein_nm"else 100
        lines.append([title,fmt(q["base"],scale=scale),fmt(q["value"],scale=scale),interval(q,scale),q["n"]])
    intro+=[f"### 0.4.33과 {name}의 첫 시드",
        table(["지표","0.4.33",name,"차이 [95% 구간]","시야"],lines)]
    to_tiny=lambda label:[dict(id=r["id"],bins=r["tiny"])for r in field_rows(label)]
    tn=paired_tiny(to_tiny(winner),to_tiny("cu33"))
    examples=[]
    for k,t in [("all","전체"),("interior","내부"),("edge","잘린 구역"),("px1","1 px"),("px2","2 px"),("px3","3 px")]:
        if k in tn:
            e=tn[k]
            examples.append([t,e["objects"],e["prior"],e["current"],pct(e["base"]),pct(e["value"]),interval(e)])
    intro+=["## 초소형 누락과 크기별 측정",
        "1~3화소의 참조는 기존 의미 있는 교집합 4화소 기준에서 병합·분할 수에 잡히지 않는다. 각각의 맞춤을 별도로 세고 검수 경계와 맞닿았는지 나눴다. 내부·외곽과 화소별 표는 같은 참조를 달리 분류한 것이다.",
        table(["초소형","개수","기존 적중","후보 적중","기존 %","후보 %","차이 [95% 구간]"],examples)]
    sizes={k:full(k)["size"]for k in ("cu33",*groups)}
    csv_export(OUTREP/"0.4.36-size.csv",{"dev":sizes})
    intro+=[f"첫 시드로 훈련한 {name}의 참조·예측별 크기 구간이다. 크기 구간을 넘어서 대응된 ID도 각자 원래 구간에 반영한다.",
        bands_table(sizes[winner]),"동일 구간인 경우만 다시 계산한 결과도 제공한다. AP*는 대비를 순위로 쓴 대용값이다. 기준은 [측정 정의](../METRICS.md)에 있다.",measure_table(sizes[winner])]
    risk_table=[]
    for t in ("G","W","T"):
        p=[r for r in risk if r["arm"]==t and r["mode"]=="predicted"]
        q=[r for r in risk if r["arm"]==t and r["mode"]=="ambiguous"]
        assert all(r["wrong"]==s["wrong"]for r,s in zip(p,q,strict=True))
        risk_table.append([t,spread([v["error_rate"]for v in p]),spread([v["capture"]for v in q]),
            spread([v["capture"]for v in p]),spread([v["precision"]for v in p]),spread([v["remaining"]for v in p])])
    intro+=["## 예상 오류로 검수 구역을 고를 수 있나",
        "양쪽 접촉 화소를 표시한 학습용 표적에서 0.5로 이진화한 오분류를 센다. 마지막 ID 경계 점수와 다르다. 시야마다 오차 우선순위 상위 10%를 골라 검토할 때 포착하는 전체 오류 비율이다. 같은 점수는 수에 비례해 배분한다. 무작위 선택 기대는 10%다. 단순 방법은 경계 확률이 0.5에 가까운 순이다.",
        table(["추가 출력","전체 오류율","단순 포착률","예상 오차 포착률","선택 영역 오류율","남은 오류율"],risk_table),
        "## 시간과 재현",
        f"훈련 24개에 든 순수 갱신 시간은 {fmt(sum(t['seconds']for t in regs)/3600)}시간이다. 시작·종료 시각 사이에 선별 대기 시간이 포함되므로 중복 합산하지 않았다. GPU 할당 최고 {fmt(max(v['mib']for v in regs),1)} MiB, 프로세스 누적 상한 {fmt(max(v['rss_mib']for v in regs),1)} MiB다. 학습 중 두 배 선형 보간의 역전파를 축별 가중합으로 계산했다. 12가지 입력과 FP64 수치미분을 확인했다. FP32 네트워크 출력의 최대 절대 차이는 4.18×10⁻⁷ 미만, 기울기의 최대 상대 L2 차이는 1.49×10⁻⁶ 미만이다. BF16 반올림으로 훈련 경로는 달라질 수 있어 모든 정식 조건에 같은 방법을 썼다.",
        "[계획](plan.md) · [절차](../REPLAY.md) · [학습별 시간](../../../target/cu-study/reports/0.4.36-training.csv) · [59개 평가](../../../target/cu-study/reports/0.4.36-sim-dev.csv) · [크기별 표](../../../target/cu-study/reports/0.4.36-size.csv) · [오류 우선순위](../../../target/cu-study/reports/0.4.36-risk.csv) · [화면](../../../target/cu-study/reports/0.4.36.html)"]
    intro.append("[4회 선별과 본 학습](PILOT.md) · [CPU와 GPU 비교](DEVICE.md) · [초소형 누락 원인](UPPER.md) · [분류기 재학습](REFIT.md) · [공개 사진 실험](PHOTO.md)")
    save(HERE/"v36/RESULTS.md",intro)
    put(DEV/"report.json",dict(inputs=signature([Path(__file__).resolve(),DEV/"summary.json"]),changes=contrasts,tiny=tn))
    print("24 jobs, 59 evaluations, 21 groups verified",select,flush=True)

if __name__=="__main__":report()
