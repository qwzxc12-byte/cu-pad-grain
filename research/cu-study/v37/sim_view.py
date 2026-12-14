"""Draw all 108 test fields created after the freeze, in generator order. Compare saved IDs to every score."""
from pathlib import Path
import sys,os
os.environ["CUDA_VISIBLE_DEVICES"]="-1"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37.sim_report import (SYN,selection,get_rows,cases,common_row,HEAD,LABEL,LEGEND,VINTAGE,measure_error,SETS,NAMES)
from v37.contrasts import *
from v36.figures import setup_item,add_item,final_view
from v36.view import UNITS,LOWER
from viewer import REPORT,metric,bullets,grid,details,para
from itertools import islice

SELECTED=("cu33","r3","cu32","v36","T-protect","T-refit","A-wall","D-rules","E-B2","E-refit","G-B2","W-B2","T-B2")
FOCUS="T-protect"


def profiles(t):
    bars=[]
    for name in SELECTED:
        vals={}
        for key in UNITS:
            a=t[name]
            u=a["tiny_audit"][key]["recall"] if key in ("edge","interior")else a["scores"][key]
            vals[key]=[None if u is None else u*(1 if key=="wasserstein_nm"else 100),None]
        bars.append(dict(label=LABEL[name],mark="base"if name=="cu33"else "target"if name==FOCUS else "",values=vals))
    metrics={}
    for k,(s,unit,note)in UNITS.items():
        high=max(v["values"][k][0]or 0 for v in bars)
        cap=max(4,int(np.ceil(high/4))*4)if k in LOWER else 100
        assert high<=cap
        metrics[k]=metric(s,unit,note,top=cap,lower=k in LOWER)
    return metrics,bars


def case_name(case):
    return " · ".join(LEGEND[t+" / "+v]for t,v in zip(("preset","look","layout","case"),case,strict=True))


def box(suite,models,records,r,i):
    z=records["cu33"][i]
    q=records[FOCUS][i] if FOCUS in models else records["cu32"][i]
    assert z["case"]==r["case"] and z["id"]==r["id"]
    change=q["metrics"]["instance_f1_50"]-z["metrics"]["instance_f1_50"]
    title=f"{i+1:03d} · {case_name(r['case'])} · {delta(change)}점"
    detail=f"정답 {q['info']['n']}개 중 초소형 {q['tiny']['all']['n']}개가 있습니다. 초소형 적중 수는 0.4.33이 {z['tiny']['all']['hit']}개, T 분리 보강이 {q['tiny']['all']['hit']}개입니다."
    item,cut=setup_item(r,title,detail)
    for tag in models:
        entry=records[tag][i]
        assert r["id"]==entry["id"] and r["case"]==entry["case"]
        folder,key=selection(suite,tag)
        with np.load(folder/(r["id"]+".npz"),allow_pickle=False)as a:
            y=a[key]
            risk=a["error_probability"] if "error_probability"in a.files else None
        add_item(r,item,cut,LABEL[tag],entry,y,risk,tag==FOCUS)
    return item


def main():
    doc=get(SYN/"report.json")
    assert doc["token"]==sha(LOCK)
    checked(doc["inputs"])
    table=doc["summaries"]["fresh"]
    metrics,bars=profiles(table)
    values={k:get_rows("fresh",k)for k in SELECTED}
    rows=[]
    data=[]
    for i,f in enumerate(cases("fresh")):
        data.append(box("fresh",SELECTED,values,f,i))
        base=values["cu33"][i];new=values[FOCUS][i]
        rows.append([str(i+1),case_name(f["case"]),base["info"]["n"],base["info"]["predicted"],new["info"]["predicted"],
                     pct(base["metrics"]["instance_f1_50"]),pct(new["metrics"]["instance_f1_50"]),
                     pct(base["metrics"]["size_error"]),pct(new["metrics"]["size_error"])])
        if (i+1)%18==0:print("Independent field and map verification",i+1,flush=True)
    assert len(data)==108
    extra=details("새 시험의 13개 방법",grid(["비교",*HEAD],[common_row(table,k)for k in SELECTED]))
    extra+=details("시야마다 결정립을 몇 개로 나누었나",grid(["번호","조건","정답","기존 수","T 수","기존 F1","T F1","기존 D50 오차","T D50 오차"],rows))
    overview=[]
    for group in SETS:
        for tag in ("cu33","v36",FOCUS,"T-refit"):
            overview.append([NAMES[group],*common_row(doc["summaries"][group],tag)])
    extra+=details("기존 두 시험과 새 시험 비교",grid(["시험","방법",*HEAD],overview))
    a=table["cu33"]["scores"];b=table[FOCUS]["scores"]
    s=doc["guard"]["fresh"]["routes"]
    n=s.get("cu_affinities",0)
    method=bullets(
        f"0.4.33의 연결 경로를 사용한 {n}시야에는 기존 번호를 그대로 유지했습니다. V 보강은 현미경 경로에서만 작동합니다. 판정은 영상 통계로 정합니다.",
        "T 분리 보강은 초소형의 연결을 조절하는 연구 조건입니다. T와 E의 분류기 재학습은 같은 후보에서 영역 쌍을 나누는 분류기를 다시 맞춰 본 보조 비교입니다.",
        "결정립 F1은 IoU 0.50 이상으로 짝지은 비율을 사용합니다. D50은 면적을 원으로 환산한 지름의 중앙값입니다. 두 오차 평균은 시야별 개수와 D50 절대상대오차에 같은 비중을 둡니다.",
        "과병합은 여러 정답이 포함된 예측 영역을, 과분할은 여러 예측에 걸친 정답 영역을 강조합니다. 같은 곳에서 둘 다 생길 수 있습니다. 회색으로 어두운 구역은 측정에서 제외했습니다.",
        "초소형 누락은 작은 배율에서 자홍색 원으로 둘러쌉니다. 확대하면 누락된 화소만 보입니다. 예상 오류는 G·W·T의 자체 예측 중 상위 10%로, 동점까지 포함합니다.",
        "표에서 병합과 분할은 정답 100개당 개수입니다. 지름과 분포 단위는 생성한 화소 크기에서 계산했습니다. 같은 생성기 안에서 비교한 결과이며 생산 장비의 오차는 알 수 없습니다.")
    result=final_view(REPORT/"0.4.37-sim.html",dict(items=data,metrics=metrics,scores=bars),
        version="0.4.37  /  합성 시험",scope="고정 후 생성 · 108시야 · 첫 시드",title="결정립을 몇 개로 나누었나",
        lead=f"기존 0.4.33의 결정립 F1은 {pct(a['instance_f1_50'])}점입니다. T 분리 보강은 {pct(b['instance_f1_50'])}점, 초소형 재현율은 {pct(b['tiny'])}%입니다.",
        focus="0.4.33 · 개수와 D50의 오차 평균",value=pct(measure_error(a))+"%",base="T 분리 보강은 "+pct(measure_error(b))+"% · 낮을수록 좋음",
        charthead="새 합성 시야에서 비교한 13개 방법",chartnote="주황은 0.4.33, 녹색은 T 분리 보강입니다. 초소형부터 전체 분포까지 지표를 선택할 수 있습니다.",
        details=extra,choice="새 108개를 생성 순서로 모두 넣고 시료 바깥의 빈 여백만 잘랐습니다. 선택창의 변화량은 T 분리 보강과 0.4.33의 결정립 F1 차이입니다. 패널은 결정립 F1과 예측한 개수입니다.",
        method=method)
    put(D/"0.4.37-sim-view.json",dict(result,token=sha(LOCK)))
    print(result,flush=True)


def check():
    for suite in SETS[:2]:
        rows={k:get_rows(suite,k)for k in VINTAGE}
        for i,f in enumerate(islice(cases(suite),3)):
            a=box(suite,VINTAGE,rows,f,i)
            assert len(a["panels"])==4
    print("Tested 24 prior overlays with recorded scores")


if __name__=="__main__":
    if "--check"in sys.argv:check()
    else:main()
