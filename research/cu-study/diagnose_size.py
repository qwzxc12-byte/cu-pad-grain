"""Render the historical study of size effects; use same routines for the locked ID experiments."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parent))
from common import *
from tables import name,fmt,pct,delta,table,save
from bench import paired,OLD_NAMES
import numpy as np
import csv

BINS=dict(tiny="초소형",small="소형",medium="중형",big="대형",huge="초대형")
GROUPS=dict(all="전체",interior="내부",edge="검수 외곽",px1="1화소",px2="2화소",px3="3화소",px4plus="4화소 이상")


def paired_tiny(rows,old):
    assert [v["id"]for v in rows]==[v["id"]for v in old]
    assert len({v["id"]for v in rows})==len(rows)
    out={}
    for key in GROUPS:
        a,b=[np.array([[x["bins"][key]["hit"],x["bins"][key]["n"]] for x in z])for z in (rows,old)]
        assert np.array_equal(a[:,1],b[:,1])
        n=int(a[:,1].sum())
        if not n:continue
        r=paired(a[:,0],b[:,0],a[:,1],b[:,1])
        assert abs(r["value"]-a[:,0].sum()/n)<1e-12
        out[key]=dict(**r,objects=n,current=int(a[:,0].sum()),prior=int(b[:,0].sum()),has_targets=int((a[:,1]>0).sum()))
    return out


def small_table(result,reference,candidate):
    items=[]
    for k,r in result.items():
        row=[GROUPS[k],r['has_targets'],f"{r['prior']:,}/{r['objects']:,}",pct(r['base']),
             f"{r['current']:,}/{r['objects']:,}",pct(r["value"]),delta(r["diff"])," ~ ".join(map(delta,r["diff_ci"]))]
        items.append(row)
    return table(["초소형","대상 있는 시야",reference+" 적중", "%",candidate+" 적중","%","차이 %p","95% 구간"],items)


def bands_table(summary):
    rows=[]
    for k,r in summary["bins"].items():
        rows.append([BINS[k],r["truth"],r["match"],pct(r["precision"]),pct(r["recall"]),pct(r["f1"]),pct(r["matched_iou"]),
                     r["cuts"],r["in_merge"],r["split"]])
    return table(["참조 구간","개수","일치","정밀도","재현율","F1","일치 IoU","잘림","병합 연루","분할"],rows)


def measure_table(summary):
    rows=[]
    for k,r in summary["bins"].items():
        rows.append([BINS[k],r["exact_support"],r["tp"],*[pct(r[v])for v in ("exact_recall","exact_f1","exact_pq","ap50","ap")],
                     fmt(r["ari"],3),fmt(r["vi"],3),pct(r["missing_rate"]),pct(r["matched_errors"]["ecd"])])
    return table(["크기","시야","동일 구간 적중","재현율","F1","PQ","AP50*","AP*","ARI","VI bit","미배정 %","대응 ECD 오차 %"],rows)


def csv_export(path,dataset):
    fields=[]
    for group,models in dataset.items():
        for tag,item in models.items():
            for k,d in item["bins"].items():
                fields.append(dict(dataset=group,method=tag,band=k,
                              **{key:v for key,v in d.items()if key!="matched_errors"},
                              **{"matched_err_"+key:v for key,v in d["matched_errors"].items()}))
    path.parent.mkdir(parents=True,exist_ok=True)
    with path.open("w",encoding="utf-8-sig",newline="")as f:
        w=csv.DictWriter(f,list(fields[0]))
        w.writeheader()
        w.writerows(fields)
    with path.open(encoding="utf-8-sig",newline="")as f:
        restored=list(csv.DictReader(f))
    for x,y in zip(fields,restored,strict=True):
        assert all(y[k]==("" if v is None else str(v)) for k,v in x.items())
    return len(fields)


def main():
    base=OUT/"history"
    s=[]
    results={}
    export={}
    s.append("# 경계를 잘 찾아도 작은 결정립을 놓치는 이유")
    s.append("기존 합성 시험을 같은 번호 지도에서 다시 집계했다. 실사진의 결정립 번호나 물리 크기를 예측해 정답으로 쓰지 않았다. 두 세트는 같은 생성기의 다른 108시야씩이다. 아래 진단은 0.4.33이 확정된 뒤 원인을 찾기 위해 추가했다. 후속 후보는 이 결과를 보고 시험하지 않았으며, 주 지표와 문턱을 바꾸지 않는다.")
    s.append("**초소형 전체에서 늘어난 검출 수는 검수 영역에 걸친 조각에서 나왔다.** 두 시험 모두 내부만 계산하면 점추정치는 내려갔고, 구간은 0을 지난다. 둘레에 걸린 큰 결정립의 일부가 작은 것으로 보일 가능성이 있다. 외곽과 맞닿았다는 사실만으로 실제 크기를 복원할 수 없다. 따라서 작고 온전히 보이는 결정립 인식이 개선됐다는 증거는 부족하다.")
    s.append("기존 병합·분할 판정은 의미 있는 교집합이 4화소 이상이어야 한다. 검증에서 0~하위 10% 경계 36.108 nm 미만인 393개와 아래 시험의 초소형 전체는 관찰 면적이 1~3화소여서 해당 기준의 0건은 해석할 수 없다. 접촉 쌍과 미검출 물체 자체를 별도로 살폈다. 내부는 검수한 원본 격자에서 상하좌우로 무효 위치나 화면 밖에 닿지 않은 참조다. 작은 시야 일부에만 초소형이 있어 0개인 시야도 재표집에 포함했다.")
    s.append("부트스트랩은 Die 108단위로 10,000번 짝지어 표집하고 같은 표집에서 적중 수 합을 대상 수 합으로 나눈다. 표의 차이는 0.4.33에서 0.4.32를 뺀 값이다. 내부·외곽과 1~3화소는 서로 다른 분류 축이라 함께 더하지 않는다. 결과를 본 뒤 추가한 원인 분석이므로 이 구간은 탐색적이다.")
    for g,title in [("original","첫 번째"),("second","두 번째")]:
        details={tag:get(base/"tiny"/g/(tag+".json"))for tag in OLD_NAMES}
        sizes=export[g]={tag:get(base/"size"/g/(tag+".json"))["summary"]for tag in OLD_NAMES}
        delta33=results[g]=paired_tiny(details["cu33"]["rows"],details["cu32"]["rows"])
        assert "px4plus" not in delta33
        s.append(f"## {title} 합성 시험")
        s.append(small_table(delta33,"0.4.32","0.4.33"))
        rows=[]
        for tag,r in details.items():
            a=r["summary"]["all"]
            b=get(base/"synthetic"/g/(tag+".json"))["summary"]
            contacts=b["contacts"]["tiny_neighbor"]
            assert a["no_id"]+a["partial_id"]+a["assignment"]==0
            rows.append([name(tag),a["hit"],a["miss"],a["contained"],pct(a["absorbed_misses"]),a["dominant_mix"],
                        a["split_pixels"],a["spread"],f"{contacts['collapsed']:,}/{contacts['n']:,}",contacts['unresolved'],
                        fmt(b["instances"]["omitted_small"]["d50_shift_nm"]["mean"])])
        s.append(table(["방법","적중","미검출","완전 흡수","미검출 중 %","일부 흡수","나뉨","전체 중 다중 ID","이웃 연결","미판정 쌍","D50 이동 nm"],rows))
        s.append("미검출은 IoU 0.50 이상의 일대일 짝이 없는 경우다. 한 예측 ID가 해당 결정립 전체와 다른 결정립 화소까지 포함하면 완전 흡수, 절반 초과만 포함하면 일부 흡수, 그 외 여러 ID에 걸치면 나뉨으로 셌다. 두 시험 모두 미배정으로 인한 별도 미검출은 없었다. 다중 ID는 적중 여부와 관계없이 한 참조 위에 양수 번호가 둘 이상인 경우다. 이웃 연결은 3화소 이하 참조에 인접한 서로 다른 두 ID에서 과반을 차지한 예측이 같은 경우다. 어느 쪽이든 과반 예측이 없으면 미판정이다. D50 이동은 놓친 초소형만 참조 목록에서 뺐을 때 시야별 중앙 ECD가 평균적으로 얼마나 바뀌는지 나타낸다. 실제 전체 예측 오차와 구별한다.")
        a=sizes["cu33"]
        s.append("### 0.4.33의 크기별 성능")
        s.append(bands_table(a))
        s.append("정밀도는 예측 구간 기준, 재현율은 참조 구간 기준이다. IoU 평균은 대응한 경우에 한정한다. 병합 연루와 분할 열은 원래 4화소 규칙이며 초소형에서는 실제 오류 빈도를 보여 주지 못한다.")
        s.append(measure_table(a))
        s.append("앞 표와 달리 재현율·F1·PQ·AP는 예측 구간이 참조와 일치해야 한다. *표시는 밝기 차를 이용해 순위를 매긴 AP다. ARI와 VI는 해당 참조 집합 내에서 계산한다. 대응 ECD 오차는 크기 구간이 달라도 원래 일대일로 찾아낸 결정립끼리만 계산한다. 백분율·점수는 100배 척도이며 ARI는 원척도다.")
        move=a["movement"]
        s.append(table(["정답에서 예측으로",*BINS.values()],[ [k,*v]for k,v in zip(BINS.values(),move)]))
        s.append(f"표에 들어간 {sum(map(sum,move)):,}개의 검출 짝 중 {pct(a['band_change'])}%가 다른 크기 구간으로 이동했다. 미검출은 이 표에 없다. 검출률이 낮으면 찾아낸 소수만으로 구간 이동률이 작아질 수 있다.")
    s.append("## 검산과 후속 비교")
    s.append("모든 864장·모델 조합에서 이전 참조 수, 검출 수, 구간별 IoU·정밀도·재현율·분할·병합, 외곽 개수를 다시 확인했다. check_size.py의 5개 검사는 누락·정확히 절반 겹침·최적 대응·구간 경계 이동과 40개 난수 사례의 화소쌍 및 엔트로피 대조를 포함한다. tiny.py의 두 예제는 완전·일부 흡수 및 나뉨이 중복 없이 더해지는지 확인한다. 후속 비교에서도 기존 모든 초소형을 유지하고 내부·외곽과 1·2·3화소를 보조로 함께 기록한다.")
    s.append("계산법은 [크기별 지표](SIZE-STRATA.md), 원수치는 [네 모델 크기별 요약 CSV](../../target/cu-study/reports/size-history.csv)와 target/cu-study/history 아래의 size, tiny, synthetic 세 폴더에 있다. 표시된 nm는 모의 시야의 축별 스케일이다. 실제 이미지의 검출 한계로 바꿔 읽을 수 없다.")
    put(base/"tiny/comparison.json",results)
    rows=csv_export(OUT/"reports/size-history.csv",export)
    save(HERE/"SIZE-AUDIT.md",s)
    print(rows,"size-category records and",len(s),"report sections")


if __name__=="__main__":main()
