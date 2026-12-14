"""Check the predeclared guards a second time. Do not substitute a new winner after viewing test results."""
from pathlib import Path
import os,sys,csv
os.environ["CUDA_VISIBLE_DEVICES"]="-1"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37.contrasts import *
from collections import Counter
from statistics import median

REVIEW=D/"contexts"
PRACTICE=D/"operation"
SYN=D/"synthetic"
REP=OUT/"reports"
MAIN="unseen-sources"
KNOWN="known-source"
NSET={"original":"기존 1","second":"기존 2","fresh":"신규"}
FLOOR={"nominal":"원본","contrast":"저대비","bright":"밝기 증가","slope":"조명 기울기","noise":"잡음","blur":"흐림","resample":"해상도 축소"}
SYNTEST={"final_f1":("경계 F1","max_synthetic_f1",1),"tiny":("초소형 재현율","tiny",1),
     "merge_excess":("과병합","max_new_topology",-1),"split_excess":("과분할","max_new_topology",-1),
     "count_error":("개수 오차","count_and_size",-1),"size_error":("중앙 지름 오차","count_and_size",-1)}
AVAILABLE=("r3","cu31","cu32","photo","cu33","V","v35","v36")


def passed(x):return "충족"if x else"미달"
def target(x):return ["달성"if (x>v if v==.90 else x>=v)else"미달"for v in (.80,.85,.90)]
def rawset(x):return [pct(x[k])for k in CORE]


def votes(s):
    x=s["center"]
    return dict(merged=x["different"]["errors"],splits=x["same"]["errors"],missing=x["different"]["unknown"]+x["same"]["unknown"])


def guard_single(t,u,n):
    x=t["scores"];b=u["scores"]
    gaps={k:x[k]-b[k] for k in SYNTEST}
    flags={k:gaps[k]*sign>=-FORMULA[rule]for k,(_,rule,sign)in SYNTEST.items()}
    flags["missing"]=all(t["missing"][key]==0 for key in ("size_error","count_error"))
    assert sorted(k for k,v in flags.items()if not v)==sorted(n)
    return gaps,flags


def best_photo():
    with (REP/"0.4.37-scores.csv").open(encoding="utf-8-sig",newline="")as f:records=list(csv.DictReader(f))
    assert len(records)==520
    candidates=[q for q in records if q["condition"]!="raw"]
    first=max(candidates,key=lambda v:float(v["f1"]))
    assert first["condition"]=="mix" and first["id"]==SINGLE["pseudo"][1]
    close(float(first["f1"]),view(AUX)["macro"]["f1"])
    return dict(test_rows=len(candidates),best_id=first["id"],variant=first["condition"],score=float(first["f1"]))


def report():
    plan,token=locked()
    paths=[REG/"primary.json",REG/"groups.json",REG/"sensitivity.json",REG/"errors.json",REVIEW/"assessed.json",
        REVIEW/"contact-guard.json",REVIEW/"recount.json",D/"robust/summary.json",SYN/"report.json",
        PRACTICE/"summary.json",D/"compatibility/checked.json",D/"ledger.json"]
    docs=[get(f)for f in paths]
    for q in docs:
        if "token"in q:assert q["token"]==token
        checked(q.get("inputs",q.get("source",{})))
    main,groups,sense,errs,confirm,guard,extra,robust,sim,operation,compat,cost=docs
    additional=confirm["results"]
    earlier=view("cu33");candidate=view(CANDIDATE)
    diff=pairset(candidate,earlier)
    expected={"f1":FORMULA["min_f1"],"weak":FORMULA["min_weak"],"precision":-FORMULA["precision"],"unique":-FORMULA["unique"]}
    outcomes={};rows=[]
    for name,limit in expected.items():
        key="weak_recall"if name=="weak"else name
        v=diff[key]
        flag=v["delta"]>=limit
        outcomes[name]=flag
        rows.append([LABELS[key],pct(v["reference"]),pct(v["value"]),delta_ci(v),delta(limit)+" 이상",passed(flag)])
    assert outcomes==main["flags"] and not outcomes["f1"]
    a,b=(votes(additional[t]["scores"]["history"])for t in ("cu33",CANDIDATE))
    relation={k:b[k]<=a[k]for k in a}
    assert relation==guard["flags"]
    for k,name in (("merged","병합 오류"),("splits","분할 오류"),("missing","미판정")):
        rows.append([name,a[k],b[k],f"{b[k]-a[k]:+d}","증가 없음",passed(relation[k])])
    terms={}
    assert operation["selected"]==["cuda"]and operation["samples"]==36
    for d in operation["selected"]:
        ref=operation["devices"][d]["cu33"]
        test=operation["devices"][d]["v36"]
        factor=test["median"]/ref["median"]
        assert abs(factor-test["ratio"])<1e-9
        terms[d]=bool(test["valid"]and operation["guard"][d])
        rows.append([d.upper()+" 시야 초",fmt(ref["median"],3),fmt(test["median"],3),fmt(factor,3)+"배","1.5배 이내·OOM 없음",passed(terms[d])])
    points=[];tests={}
    for s in SETS:
        units=sim["summaries"][s]
        x=sim["guard"][s]
        gaps,ok=guard_single(units[CANDIDATE],units["cu33"],x["problems"])
        tests[s]=ok
        points.append([NSET[s],*[delta(gaps[k])for k in SYNTEST],units[CANDIDATE]["missing"]["size_error"],passed(all(ok.values()))])
    registry=best_photo()
    assert not all(outcomes.values())
    summary=dict(photo=outcomes,contacts=relation,times=terms,simulation=tests)
    accepted=all([*outcomes.values(),*relation.values(),*terms.values(),*[v for q in tests.values()for v in q.values()]])
    assert not accepted and CANDIDATE==plan["primary"]and plan["photo"]=="V-add"
    combined=[]
    base=earlier["macro"]
    for k in AVAILABLE:
        src=view(k)
        combined.append([NAMES_REAL[k],*rawset(src["macro"]),delta_ci(paired(src,earlier)),delta_ci(paired(src,view("r3")))])
    byset=[]
    results=[]
    for k in ("r3","cu32","cu33","v35","v36"):
        a=view(k)["macro"]
        b=additional[k]["lines"][MAIN]["macro"];c=additional[k]["lines"][KNOWN]["macro"]
        byset.append([NAMES_REAL[k],pct(a["f1"]),pct(b["f1"]),pct(c["f1"]),pct(b["precision"]),pct(b["weak_recall"]),
                     delta_ci(additional[k]["paired"][MAIN]["f1"])])
        results.append(["실사 회귀 7편",NAMES_REAL[k],pct(a["f1"]),*target(a["f1"])])
    for key in ("cu33","v35","v36"):
        a=additional[key]["lines"][MAIN]["macro"]["f1"]
        results.append(["추가 3편",NAMES_REAL[key],pct(a),*target(a)])
    for s in SETS:
        a=sim["summaries"][s]["cu33"]["scores"]["final_f1"]
        results.append(["합성 "+NSET[s],"0.4.33",pct(a),*target(a)])
    freshwinner=max(METHODS,key=lambda k:additional[k]["lines"][MAIN]["macro"]["f1"])
    win=additional[freshwinner]["lines"][MAIN]["macro"]["f1"]
    top_set=[k for k in METHODS if isclose(additional[k]["lines"][MAIN]["macro"]["f1"],win,abs_tol=1e-12)]
    winner_labels="·".join(NAMES_REAL[k]for k in top_set)
    floor=robust["by_floor"][0]
    highest=robust["summary"][floor]
    minimal=robust["by_drop"][0]
    check=operation["parity"]
    fallback=("장치 전환 허용차를 충족했다."if check["passed"]else
        f"**장치 전환의 수치 일치 시험은 실패했다.** 예외를 주입하고 CPU로 전환한 뒤 9개 출력층과 원래 GPU 출력을 대조했다. 재확인한 최대 절대차는 {check['gap']:.9f}이고 기준은 0.000100 미만이다. 정상 장치 속도와 구분하며 혼합 장치 사용을 권하지 않는다. [모든 차이와 실패 기록](OPERATION.md)")
    judge=[
      "# 0.4.37 최종 시험과 적용 결정",
      "**기존 운영 설정을 유지한다. 0.4.33을 후속 실사 검증의 기준으로 남긴다.** 고정한 V 보강은 기존 7편에서 경계 F1이 +0.08점 변했다. 채택에 필요한 +1점에 미달했고 신규 3편에서는 모두 낮아졌다. 새 자료의 0.4.33은 초기 R3보다 9.96점 낮아 R3도 계속 비교해야 한다. 임시 라벨 결합은 7편에서 가장 높은 점수를 기록했지만 사전에 정한 보조 조건이다. 이 시험으로 채택 대상을 다시 고르지 않았다.",
      "## 세 가지 질문에 대한 선택",
      f"1. **경계 F1 관측 최고점**은 기존 회귀 7편에서 임시 라벨 결합 76.53점이다. 단독과 결합을 포함한 분할 결과 {registry['test_rows']}개를 비교했다. 원시 경계 지도의 점수는 따로 분리했다. 추가 3편에서는 12개 방법 중 {winner_labels}의 {pct(additional[freshwinner]['lines'][MAIN]['macro']['f1'])}점이 가장 높았다. 집계 대상과 출처 수가 다르다.",
      f"2. **촬영 조건에 대한 안정성**은 원본과 여섯 변형에서 최저 F1을 가장 높게 유지한 {NAMES_REAL[floor]}를 기준으로 본다. 가장 낮은 조건은 {FLOOR[highest['worst_condition']]}이고 {pct(highest['worst_f1'])}점이었다. 원본 대비 하락폭만 가장 작은 방법은 {NAMES_REAL[minimal]}이다. 시험한 다섯 방법에 대한 결과이며 임시 라벨 결합은 이 변형 비교에 포함되지 않았다.",
      "3. **회사 검증에 가져갈 기준**은 현행 운영본과 초기 R3, 0.4.33이다. 0.4.32는 새 6개 구역에서 모두 R3로 복귀했고 번호까지 같았다. 공정별 실제 결정립 ID와 교정된 화소 간격이 확보되기 전에는 크기 측정 성능을 근거로 현장 버전을 바꿀 수 없다. 연구용 가중치를 앱에 등록하거나 운영본을 교체하지 않았다.",
      "## 실제 공개 사진의 회귀 점수",
      table(["방법","경계 F1","정밀도","재현율","약경계","일대일","0.4.33 대비 [95%]","초기 대비 [95%]"],combined),
      "단독 V와 두 결합의 첫 시드다. F1은 100점 척도, 정밀도와 재현율은 %다. 원래 7편 안에서 적중 수를 합치고 논문을 동일하게 평균했다. 일대일은 시야 평균이다. 신뢰구간은 같은 출처를 짝지어 10,000회 재표집했다. 다수 후보를 비교한 뒤 우수한 결과가 우연히 나타날 가능성을 배제할 수 없다.",
      "## 처음 본 논문과 기존 출처의 새 그림",
      table(["방법","기존 7편","신규 3편","기존 1편 추가","신규 정밀도","신규 약경계","신규 0.4.33 대비 ΔF1 [95%]"],byset),
      "추가 3편에서 V 보강은 63.14점에서 61.08점으로 하락했다. 논문별 약한 선의 빈도와 검수 방식이 다르므로 같은 열에서만 비교한다. 확대 구역, 다른 검출기 사진과 점쌍은 독립 자료 수를 늘리는 데 사용하지 않았다. 새 사진의 선과 점쌍은 Codex가 판독했다. 전문가 합의와의 차이, 3개 출처 밖의 변동은 신뢰구간에 반영되지 않는다.",
      "## V 보강의 채택 조건",
      table(["기준","0.4.33","V 보강","차이 또는 배율","통과 범위","결과"],rows),
      "평가 전 고정한 조건을 적용했다. 경계·일대일 F1은 점수, 약경계와 정밀도 차이는 %p, 점쌍은 같은 201쌍에서 중심 ID로 센 건수다. 처리 속도는 GPU에서 검증 4시야를 각 3회 처리한 중앙값으로 비교했다. CPU 속도 항목은 중단 요청에 따라 채택 평가에서 제외했으며 통과로 세지 않았다. 메모리 예외를 일부러 주입한 점검은 실제 메모리 초과 횟수에 넣지 않았다.",
      fallback,
      table(["합성 시험","경계 F1","초소형","병합","분할","개수 오차","D50 오차","D50 결측","결과"],points),
      "합성 표는 V 보강 제품 경로에서 0.4.33을 뺀 값이다. 경계 F1 −0.5점과 초소형 재현율 −1%p까지, 100개당 병합·분할은 각각 +0.5까지 허용했다. 개수와 중앙 등가원지름의 절대상대오차는 각각 +1%p까지, 지름 결측은 0건이어야 한다. 원래 연결 경로를 탔을 때 같은 결과가 나온 것은 경로가 유지됐기 때문이다. [별도 다중 과제 비교](SYNTHETIC.md)도 함께 본다.",
      "## 원래 2 px 경계 F1 목표",
      table(["대상","방법","F1","80 이상","85 이상","90 초과"],results),
      "종전 회귀 사진의 목표와 합성 사진의 목표는 구분한다. 새 3편은 같은 수치 구간을 참고로만 표시했다. 합성에서 90점을 넘어도 실제 측정 정확도에 대한 보장이 없다.",
      "## 근거",
      "- [주 효과와 논문별 차이](PRIMARY.md) · [민감도](SENSITIVITY.md) · [누락·과검출](ERRORS.md) · [구조](ARCHITECTURE.md) · [학습](LEARNING.md) · [라벨](BUDGET.md) · [비지도](UNSUPERVISED.md)",
      "- [새 사진](SUPPLEMENT.md) · [점쌍](CONTACTS.md) · [검출기](CAMERA.md) · [강건성](STABILITY.md) · [개체 및 크기](MEASUREMENT.md) · [초소형](SMALL.md)",
      "- [실행 기록](RUNS.md) · [기기와 메모리](OPERATION.md) · [기존 프로젝트와 복구](COMPATIBILITY.md) · [사전 계획](plan.md) · [종합 답변](../RESULTS.md)"]
    save(HERE/"v37/RESULTS.md",judge)
    put(D/"decision.json",dict(token=token,inputs=signature([*paths,Path(__file__).resolve(),REP/"0.4.37-scores.csv"]),
        acceptable=accepted,baseline="cu33",candidate=CANDIDATE,checks=summary,observed=registry,top_new=freshwinner,ties_new=top_set,
        stable=floor,minimum_drop=minimal,changed_app=False,measured_at=now()))
    print("Policy",accepted,summary,registry,"new",freshwinner,"minimum",floor,"drop",minimal)


if __name__=="__main__":report()
