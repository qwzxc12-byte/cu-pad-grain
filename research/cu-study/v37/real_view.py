"""Rebuild the real-photo viewer from archived ID maps. No fitting or model loading."""
from pathlib import Path
import sys,os
os.environ["CUDA_VISIBLE_DEVICES"]="-1"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37.contrasts import *
from v37 import held
from score import rule
from domain import edges
from viewer import raw_item,panel_map,append_panel,metric,grid,details,para,bullets,REPORT
from v36.figures import final_view
from history import historical_fields
from collections import Counter

MAIN=held.MAIN
KNOWN=held.KNOWN
ORDER=("cu33","r3","cu32","v36","v35","pseudo","V","ds","nested","convnext","resnet",
       "segformer","hybrid","paired","ssl","cu31")
NAMED={**NAMES_REAL,"nested":"축소 U-Net++","convnext":"ConvNeXt Tiny","paired":"Hybrid + R3 병합"}
CREDITS={"10.3390/nano16211424":"Kumar 외","10.3390/mi15111370":"Yang 외",
         "10.1038/s41598-017-10096-5":"Cheng 외","10.3390/ma5122731":"Frank 외",
         "10.3390/app9193993":"Ledford 외","10.3390/ma15030937":"Lin 외",
         "10.3390/ma17092149":"Comparative Study of the Impurity Effect on SnAgCu and SnZn Solder Joints with Electrodeposited Cu",
         "10.3390/ma14102486":"Wu Yue 외","10.3390/ma9060430":"Pay Ying Chia 외","10.3390/nano11071630":"Chia-Hung Lee 외"}
METRICS={
    "f1":metric("경계 F1 · 2 px","점","정밀도와 재현율의 조화평균입니다. 같은 논문의 적중 수를 합산해 F1을 구한 뒤 논문별 점수를 평균했습니다."),
    "precision":metric("정밀도","%","모델이 만든 경계 중 검수 경계로부터 2 px 이내인 비율입니다. 높을수록 잘못 그은 선이 적습니다."),
    "recall":metric("재현율","%","검수 경계 중 모델의 경계로부터 2 px 이내인 비율입니다."),
    "weak_recall":metric("약경계 재현율","%","희미하다고 표시한 경계에서 재현율을 구했습니다. 모든 시야에 약한 선이 있는 것은 아닙니다."),
    "strong_recall":metric("강경계 재현율","%","검수한 선 중 약경계에 속하지 않는 선을 평가했습니다. 강한 선이 없는 논문은 이 비율에서 제외합니다."),
    "unique":metric("일대일 F1","점","같은 경계 화소를 여러 번 맞힐 수 없도록 일대일 대응한 뒤 시야별로 평균했습니다."),
    "f1_1":metric("경계 F1 · 1 px","점","경계의 위치를 엄격히 평가하기 위해 1 px까지 허용합니다."),
    "distance_px":metric("평균 거리","px","검수 선과 예측 선 사이의 양방향 거리를 시야별로 구하고 논문 안과 논문 간에 평균했습니다. 낮을수록 가깝습니다.",None,True),
    "p95_distance_px":metric("거리 95백분위","px","시야별 거리 95백분위의 논문별 평균을 사용합니다. 거리를 계산할 수 없는 시야는 제외합니다.",None,True)
}


def reg_key(tag):
    if tag in ("nested","convnext"):return f"{tag}-r0-s{FIRST}"
    if tag=="paired":tag="hybrid"
    if tag=="v36":tag="V"
    if tag=="v35":tag="pseudo"
    return SINGLE[tag][1]


def regression_values(tag):
    if tag not in ("nested","convnext","paired"):return view(tag)
    return get(IDX/(reg_key(tag)+".json"))["results"]["pair" if tag=="paired"else "primary"]


def planes(k,tag,extra=False):
    if extra:
        data,_=held.by_id("external",tag,k)
        return data["labels"],data.get("error")
    key="labels"
    if tag in OLD_TAGS:path=OLD/"test"/tag
    elif tag in ("v35","paired"):path=REG/"extra"/reg_key(tag)/("mix" if tag=="v35" else "pair")
    else:
        path=REG/"models"/reg_key(tag)
        if tag=="V":key="primary"
        if tag=="v36":key="add"
    with np.load(path/(k+".npz"),allow_pickle=False)as z:
        return z[key],z["error"]if tag=="V"else None


def make_samples(fields,scores,extra=False):
    samples=[]
    by_key={t:{q["key"]:q for q in item["fields"]}for t,item in scores.items()}
    records=[]
    for i,f in enumerate(fields):
        k=f["key"]
        title=("신규 " if i<6 else "기존 논문 ") + k if extra else f"회귀 {i+1:02d}"
        base=by_key["cu33"][k]
        rec=[title,f["doi"],str(len(f["tiles"])),*[pct(by_key[t][k]["f1"])for t in ("r3","cu33","v35","v36")]]
        for t in ("v35","v36"):rec.append(delta(by_key[t][k]["f1"]-base["f1"]))
        records.append(rec)
        local=[]
        for j,tile in enumerate(f["tiles"]):
            x,y,w,h=cut=tile["xywh"]
            if not extra:
                old=get(OLD/"field-source"/"tiles"/tile["id"]/"meta.json")
                assert old["doi"]==f["doi"] and old["field"]==k and old["license"]==license_of(f["doi"])
            name=f"{title} · {j+1}/{len(f['tiles'])} · V {rec[-1]}"
            note=f"{f['doi']} · ({x}, {y})"
            msg=f"0.4.33 대비 경계 F1은 V 보강 {rec[-1]}점, 임시 라벨 결합 {rec[-2]}점입니다. 표시는 시야 전체의 점수이며 ‘예상 오류’는 V 단독에서만 제공합니다."
            local.append((raw_item(f,cut,name,note,msg),cut))
        for t in scores:
            r=by_key[t][k]
            y,err=planes(k,t,extra)
            assert f["doi"]==r["doi"] and len(local)==r["tiles"]
            rebuilt=rule.counts(edges(y),f["truth"],f["valid"],f["weak"],f["core"])
            assert rebuilt.tolist()==r["counts"],(t,k)
            close(prf(rebuilt)["f1"],r["f1"])
            risk=None
            if t=="V":
                assert err is not None and np.isfinite(err).all()
                v=err[f["valid"]&f["core"]]
                j=len(v)-int(np.ceil(.1*len(v)))
                risk=err>=np.partition(v,j)[j]
            vis=panel_map(f,y,uncertain=risk)
            for item,cut in local:
                append_panel(item,cut,NAMED[t],"F1 "+pct(r["f1"]),vis,t==CANDIDATE,risk is not None)
        samples.extend(v for v,_ in local)
    return samples,records


def license_of(d):
    return "CC BY 3.0"if d=="10.3390/ma5122731"else "CC BY 4.0"


def attribution(fs):
    q=[]
    for d in sorted({f["doi"]for f in fs}):
        q.append([CREDITS[d],d,license_of(d)])
    return details("사진 출처와 사용 조건",grid(["원 저자 또는 논문","DOI","라이선스"],q)
      +para("공개 그림을 회색조로 자르고 검수 선과 추론 결과를 겹쳤습니다. DOI로 원문을 확인할 수 있습니다.",
            "CC BY 4.0  https://creativecommons.org/licenses/by/4.0/  ·  CC BY 3.0  https://creativecommons.org/licenses/by/3.0/"))


def bars_and_table(scores,n):
    bars=[]
    table_rows=[]
    aligned(list(scores.values()))
    for t,s in scores.items():
        v=recompute(s,n)
        ref=scores["cu33"]
        pairs=paired(s,ref)
        vals={k:[None if v[k]is None else v[k]*(1 if k.endswith("_px")else 100),None]for k in METRICS}
        bars.append(dict(label=NAMED[t],mark="base" if t=="cu33"else "target"if t==CANDIDATE else "",values=vals))
        table_rows.append([NAMED[t],*[pct(v[k])for k in CORE],delta_ci(pairs)])
    return bars,grid(["조건","F1","정밀도","재현율","약경계","일대일","ΔF1 [95%]"],table_rows)


def main(extra):
    _,token=locked()
    fs=[]
    methods=tuple(t for t in ORDER if not extra or t in METHODS)
    if extra:
        assert set(methods)==set(METHODS)
        db=get(held.ROOT37/"assessed.json");assert db["token"]==token
        fact=db["results"]
        scores={t:fact[t]["lines"][MAIN]for t in methods}
        more={t:fact[t]["lines"][KNOWN]for t in methods}
        for group in (scores,more):
            fs.extend(held.field(r["key"])for r in group["cu33"]["fields"])
        both={t:dict(fields=scores[t]["fields"]+more[t]["fields"])for t in methods}
        _,other=bars_and_table(more,2)
        appendix=details("기존 논문의 추가 구역만 보기 · 1편 2구역",other+para("논문이 한 편뿐이라 재표집 구간을 생략합니다."))
        label="신규 논문"
        scope="추가 판독 · 3편 8타일과 기존 1편 4타일"
        title="처음 보는 사진에서의 변화"
        version="0.4.37  /  추가 사진"
        stem="0.4.37-extra"
        choice="새 출처의 8타일을 먼저, 기존 논문의 다른 그림 4타일을 뒤에 놓았습니다. 위 막대는 새 출처의 8타일만 사용합니다."
        intro="새 출처 3편에서 측정했습니다. 같은 논문의 다른 그림은 표를 따로 두었습니다."
        limit="첫 판독과 재검토는 한 검수자가 수행했습니다. 실측한 결정립 번호와 전문가 간 합의는 확보하지 못했습니다."
    else:
        fs=historical_fields()
        both=scores={t:regression_values(t)for t in methods}
        appendix=""
        label="회귀 논문"
        scope="실제 사진 · 7편 · 14시야 · 25타일"
        title="희미한 선과 새로 생긴 선"
        version="0.4.37  /  실제 사진"
        stem="0.4.37"
        choice="기존 회귀 사진의 25타일 전체를 원래 순서로 실었습니다. 사진 선택창에서 V 보강의 개선·하락 폭을 확인할 수 있습니다."
        intro="제품 채택에 필요한 F1 개선폭은 +1점입니다. 임시 라벨 결합은 미리 정한 보조 비교입니다."
        limit="기존 label192의 판독선은 자동 작성과 재검토를 거쳤습니다. 숙련자 간 합의나 물리적으로 측정한 결정립 번호가 없습니다."
    items,rows=make_samples(fs,both,extra)
    assert len(items)==(12 if extra else 25)
    bars,tab=bars_and_table(scores,6 if extra else 14)
    details_text=details(label+" · 논문별 평균과 0.4.33 대비 차이",tab+para("첫 시드만 표시합니다. 논문별 적중 수를 합치고 논문을 같은 순서로 10,000번 복원추출했습니다. 일대일 대응은 시야 단위 평균입니다."))+appendix
    details_text+=details("시야별 경계 F1과 변화량",grid(["시야","DOI","타일","R3","0.4.33","임시 라벨","V 보강","Δ임시 라벨","ΔV"],rows))
    a=scores["cu33"]["macro"];b=scores["v36"]["macro"];c=scores["v35"]["macro"]
    gap=paired(scores["v36"],scores["cu33"])
    method=bullets("주황색은 기존 0.4.33, 녹색은 개발 단계에서 지정한 V 보강입니다. 모든 새 가중치는 첫 시드인 20261214를 사용했습니다.",
        "V 보강은 기존 확률보다 V가 큰 곳에서 양의 차이의 25%를 더합니다. 임시 라벨 결합은 0.4.33과 Hybrid 임시 라벨 모델을 75 대 25로 섞습니다. 모두 원래 제품의 경로 선택을 따릅니다.",
        "구조 이름만 적힌 모델은 검증 단계에서 고른 유역분할 문턱을 씁니다. 제품은 별도의 영역 병합 단계를 거쳐 성능 차이에 후처리 효과도 포함됩니다.",
        "어둡게 가린 곳은 판독 범위에서 제외했습니다. 예상 오차는 V 단독이 스스로 매긴 오류 점수의 시야 상위 10%입니다. 실제 오탐이나 최종 제품의 실패 확률로 해석할 수 없습니다.",limit)
    method+=attribution(fs)
    panel=final_view(REPORT/(stem+".html"),dict(items=items,scores=bars,metrics=METRICS),title=title,version=version,scope=scope,
        lead=f"V 보강은 기존보다 경계 F1 {delta(gap['delta'])}점, 약경계 재현율 {delta(b['weak_recall']-a['weak_recall'])}%p입니다. 임시 라벨 결합은 F1 {pct(c['f1'])}점입니다.",
        value=pct(b["f1"])+"점",focus="V 보강 · 경계 F1",base="기존 0.4.33은 "+pct(a["f1"])+"점",
        charthead=label+"에서 비교한 첫 시드",chartnote=intro,details=details_text,choice=choice,method=method)
    put(D/(stem+"-view.json"),dict(panel,token=token))
    print(panel,flush=True)


if __name__=="__main__":main("--extra"in sys.argv)
