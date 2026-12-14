"""All 18 synthetic development fields with synchronized spatial overlays."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v36.report import *
from v36.figures import *

CHART=["cu33","A-wall","C-wall","D-rules","E-rules","E-B2","G-B2","W-B2","T-B2","T-protect","D-B2"]
DISPLAY=["cu33","A-wall","D-rules","D-B2","E-rules","E-B2","G-B2","W-B2","T-B2","T-protect"]
UNITS={
    "instance_f1_50":("결정립 F1","점","IoU가 0.50 이상이고 일대일로 대응된 개별 결정립을 비교합니다."),
    "final_f1":("경계 F1 · 2 px","점","각 경계가 상대편의 경계와 2화소 이내인지를 봅니다. 결정립이 합쳐져도 이 값이 높을 수 있습니다."),
    "unique_f1":("일대일 경계 F1","점","정답 화소 하나에 예측 화소 한 개만 허용합니다."),
    "pq":("PQ","점","IoU가 0.50보다 큰 일대일 대응을 사용해 인식과 겹침을 함께 봅니다."),
    "count_error":("개수 오차","%","낮을수록 좋습니다. 검수 경계에서 잘린 대상을 포함한 시야별 개수의 절대상대오차입니다."),
    "size_error":("중앙 ECD 오차","%","낮을수록 좋습니다. 각 시야의 등가원지름 중앙값을 기준으로 절대상대오차를 구했습니다."),
    "merge_excess":("과병합","100개당","낮을수록 좋습니다. 의미 있게 섞인 검수 대상 중 병합 때문에 줄어든 수를 셉니다."),
    "split_excess":("과분할","100개당","낮을수록 좋습니다. 하나의 검수 대상을 여러 영역으로 나눠 늘어난 수를 셉니다."),
    "tiny":("초소형 재현율","%","참조 ECD 36.108 nm 미만 결정립 중 IoU 0.50 이상으로 확인한 비율입니다."),
    "interior":("내부 초소형","%","검수 경계에서 잘리지 않은 초소형만 따로 계산한 재현율입니다."),
    "edge":("잘린 초소형","%","검수 경계에 닿아 일부만 관측된 초소형의 재현율입니다."),
    "final_weak_recall":("약경계 재현율","%","생성기가 약한 선으로 표시한 곳의 경계 적중률입니다."),
    "wasserstein_nm":("ECD 분포 거리","nm","낮을수록 좋습니다. 개수 기준 분포를 맞추기 위해 필요한 1차 Wasserstein 거리입니다.")}
LOWER={"count_error","size_error","merge_excess","split_excess","wasserstein_nm"}


def charts(d,winner):
    metrics={}
    bars=[]
    for k in CHART:
        base=k=="cu33"
        g=anchor_row(d)if base else d["groups"][k]["mean"]
        sd={}if base else d["groups"][k]["sd"]
        values={}
        for m in UNITS:
            scale=1 if m=="wasserstein_nm"else 100
            values[m]=[scale*g[m]if g[m]is not None else None,scale*sd[m]if sd.get(m)is not None else None]
        bars.append(dict(label=TITLES[k],mark="base"if base else "target" if k==winner else "",values=values))
    for m,(s,unit,note)in UNITS.items():
        cap=max(v["values"][m][0]+(v["values"][m][1]or 0) for v in bars if v["values"][m][0]is not None)
        top=int(max(4,np.ceil(cap/4)*4)) if m in LOWER else 100
        metrics[m]=metric(s,unit,note,top=top,lower=m in LOWER)
    return metrics,bars


def show(d):
    winner=d["selection"]["challenger"]
    base=anchor_row(d)
    sample=d["groups"][winner]["mean"]
    assert winner in DISPLAY and winner in CHART
    metrics,scores=charts(d,winner)
    field_data={k:field_rows(k)for k in DISPLAY}
    items=[]
    for i,r in enumerate(sim_set("tune")):
        z=field_data["cu33"][i]
        q=field_data[winner][i]
        assert z["id"]==r["id"]==q["id"]
        gap=q["metrics"]["instance_f1_50"]-z["metrics"]["instance_f1_50"]
        title=f"{i+1:02d} · {r['id'][-6:]} · {delta(gap)}점"
        text=f"검수한 결정립 {q['info']['n']}개 중 초소형은 {q['tiny']['all']['n']}개입니다. {TITLES[winner]}의 초소형 적중 수는 {q['tiny']['all']['hit']}개입니다."
        item,cut=setup_item(r,title,text)
        for k in DISPLAY:
            a,b=(k.split("-") if k!="cu33" else ("cu33","labels"))
            parent=DEV/("cu33" if k=="cu33"else key(a,SEEDS[0]))
            with np.load(parent/(r["id"]+".npz"),allow_pickle=False)as f:
                risk=f["error_probability"]if "error_probability"in f.files else None
                add_item(r,item,cut,TITLES[k],field_data[k][i],f[b],risk,k==winner)
        items.append(item)
    data=dict(axis="방법",items=items,scores=scores,metrics=metrics)
    result=details("공통 유역분할 · 경계 단독과 다중 과제",grid(HD,[row(d,a+"-wall")for a in TAGS]))
    result+=details("연결 출력과 영역 병합",grid(HD,[row(d,k) for k in ["cu33",*[v for v in d["groups"] if not v.endswith("-wall")]]]))
    first=d["groups"][winner]["seeds"][0]
    chosen=d["selection"]["chosen"]
    note="기존 합성 경로를 유지합니다."if chosen=="cu33"else "이 후보를 다음 시험으로 넘깁니다."
    method=bullets("기존 0.4.33은 처음 확정한 한 개 모델입니다. 새 모델은 같은 자료의 세 시드 평균과 표본 표준편차입니다. 기존 망과 평균한 보조 실험은 첫 시드 하나입니다.",
        "A는 경계, B는 내부, C는 거리, D는 연결을 더합니다. E는 경계·거리·연결을 함께 학습합니다. F는 E에 기존 학습 병합을 적용합니다. G는 예상 오차를 추가합니다. W와 T는 이전 학습에서 출발하며 T만 초소형을 직접 가르칩니다.",
        "과병합은 여러 참조를 포함한 예측 영역, 과분할은 여러 예측에 걸쳐 나뉜 참조 영역을 강조합니다. 두 유형은 겹칠 수 있습니다. 여기서 초소형은 최소 교집합 4화소보다도 작아 별도로 표시합니다. 작은 배율의 자홍색 원은 누락 위치입니다. 확대하면 해당 화소만 남습니다.",
        "예상 오류는 G·W·T의 경계 분류에서 오차가 클 것으로 예측한 상위 10%입니다. 같은 점수는 모두 표시해 일부 많아질 수 있습니다. 회색으로 어둡게 처리된 곳은 검수에서 제외한 면적입니다.",
        "표의 경계와 일대일, 개체와 PQ는 100점입니다. 중앙 오차는 시야별 중앙 등가원지름의 절대상대오차입니다. 병합과 분할은 검수 100개당 초과 수입니다. 약경계·초소형·내부·외곽은 재현율 %입니다.",
        "한 생성기에서 나온 합성 자료입니다. 실제 현장의 측정 정확도는 알려져 있지 않습니다.")
    info=final_view(REPORT/"0.4.36.html",data,version="0.4.36  /  결정립 단위 측정",scope="합성 검증 · 18시야 · 3시드",
        title="경계와 결정립을 따로 채점하기",
        lead=f"{TITLES[winner]}의 결정립 F1은 {pct(sample['instance_f1_50'])}점입니다. 개수 오차는 {pct(sample['count_error'])}%, 중앙 지름 오차는 {pct(sample['size_error'])}%입니다. "+note,
        focus="개수·중앙 지름 오차 평균",value=pct(measure_error(sample))+"%",base=f"0.4.33은 {pct(measure_error(base))}% · 낮을수록 좋음",
        charthead="어떤 방법이 결정립을 잘 분리했나",chartnote="표시 지표를 바꾸면 좋은 순서로 정렬합니다. 주황은 0.4.33, 초록은 새 연구 대조입니다.",
        details=result,choice=f"검증 18개 전부를 번호 순으로 실었습니다. 화면에 표시한 F1은 결정립 단위입니다. 목록의 증감은 첫 시드 {TITLES[winner]}과 0.4.33의 차이입니다. 표본 외곽의 빈 여백만 잘랐습니다.",
        method=method)
    put(DEV/"view.json",info)
    print(info)

if __name__=="__main__":show(get(DEV/"summary.json"))
