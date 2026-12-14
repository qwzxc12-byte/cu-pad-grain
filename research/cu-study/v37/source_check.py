"""Contrast legacy fallbacks on distinct DOI sets; do not pick a new gate on these scores."""
from pathlib import Path
import sys,os
os.environ["CUDA_VISIBLE_DEVICES"]="-1"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37.decision import *
from v37.review_counts import outline

SETTINGS_BY_ORIGIN={"regression":"회귀 7편",MAIN:"신규 3편",KNOWN:"기존 논문 추가"}
METHODS_THIS=("r3","cu32","cu33","v35","v36")


def load_id(k,t):
    with np.load(REVIEW/"external"/t/(k+".npz"),allow_pickle=False)as z:return z["labels"]


def sum_rows(records):
    c=[sum(s)for s in zip(*(r["counts"]for r in records),strict=True)]
    return dict(reference=c[3],missed=c[3]-c[2],extra=c[1]-c[0],predicted=c[1],weak_n=c[5],weak_missing=c[5]-c[4])


def main():
    _,token=locked()
    a=get(REVIEW/"assessed.json");b=get(REVIEW/"recount.json")
    assert a["token"]==b["token"]==token
    checked(a["inputs"]);checked(b["inputs"])
    comps={};details=[];forecasts=[];data=[];shift={}
    raw=a["results"]
    v0=raw["r3"]["lines"][MAIN]
    align={}
    for row in v0["fields"]:
        k=row["key"]
        prior,new=load_id(k,"r3"),load_id(k,"cu32")
        trace=raw["cu32"]["traces"][k]
        assert trace["route"]=="reference_texture"and raw["cu33"]["traces"][k]["route"]=="cu_microscope"
        assert np.array_equal(prior,new)
        align[k]=dict(route=trace["route"],diff=int(np.sum(outline(prior)^outline(new))))
    assert len(align)==6
    tables=[]
    for source,desc in SETTINGS_BY_ORIGIN.items():
        get_data=lambda t:view(t)if source=="regression"else raw[t]["lines"][source]
        ref=get_data("r3")
        comp=get_data("cu33")
        v=paired(comp,ref)
        if source=="regression":assert all(x>0 for x in v["by_paper"].values())
        if source==MAIN:assert all(x<0 for x in v["by_paper"].values())
        rows=[]
        comps[source]={}
        for t in METHODS_THIS:
            actual=get_data(t)
            recompute(actual)
            s=pairset(actual,ref)
            g=actual["macro"]
            if source!="regression":
                u=b["recomputed"][t]["scores"][source]["macro"]
                for k,x in u.items():close(x,g[k])
            before=raw[t]["lines"][source]["before_f1"]if source!="regression"else None
            sums=sum_rows(actual["fields"])
            line=[NAMES_REAL[t],*[pct(g[k])for k in ("f1","f1_1","unique","precision","recall","weak_recall")],
                delta_ci(s["f1"]),pct(before)]
            rows.append(line)
            comps[source][t]=dict(sums=sums,score=g,vs_initial=s,before=before)
            data.append(dict(group=source,tag=t,**sums,**g,before=before))
        tables+=["### "+desc,table(["모델","F1","1 px","일대일","정밀도","재현율","약경계","초기 R3 대비 F1 [95%]","판독 1차"],rows)]
        omit=v["loo"]
        if omit:
            forecasts.append([desc,delta_ci(v),sum(x>0 for x in v["by_paper"].values()),delta(min(omit)),delta(max(omit))])
        for doi in sorted(ref["papers"]):
            vals=[]
            for t in ("r3","cu33"):
                p=get_data(t)
                fields=[u for u in p["fields"]if u["doi"]==doi]
                z=sum_rows(fields);vals.append(z)
            r,z=vals
            assert r["reference"]==z["reference"]and r["weak_n"]==z["weak_n"]
            details.append([desc,doi,r["reference"],r["weak_n"],pct(ref["papers"][doi]["f1"]),pct(comp["papers"][doi]["f1"]),
                       delta(v["by_paper"][doi]),z["extra"]-r["extra"],z["missed"]-r["missed"]])
        shift[source]=v
    x=shift[MAIN]
    new=comps[MAIN];base=new["r3"];curr=new["cu33"]
    old=shift["regression"]
    largest=min(x["by_paper"],key=x["by_paper"].get)
    abstain=next(t for t,k in zip(x["loo"],x["by_paper"],strict=True)if k==largest)
    assert pct(base["score"]["f1"])=="73.10" and pct(curr["score"]["f1"])=="63.14"
    assert pct(new["v35"]["score"]["f1"])=="61.90"
    text=["# 왜 이전 버전도 함께 비교해야 할까",
       f"초기 R3를 기준으로 0.4.33의 경계 F1이 기존 7편에서는 7편 모두 올랐지만 새 3편에서는 3편 모두 낮아졌다. 쌍체 차이는 각각 {delta_ci(old)}점과 {delta_ci(x)}점이다. 현재 사용 중인 프로그램, 초기 R3와 0.4.33을 같은 현장 원본에서 비교할 이유다.",
       f"새 자료에서 초기 R3와 0.4.32는 73.10점으로 동점이었다. 0.4.32가 영상 통계에 따라 6개 구역 모두에서 초기 경로로 돌아갔고 6개 번호 지도의 모든 화소가 R3와 같았다. 같은 구역에서 0.4.33은 모두 현미경 경로를 탔다. 두 버전은 가중치와 후처리 자체도 다르므로 이 차이 전부가 보호 규칙 때문이라고 해석할 수 없다. **자료 출처를 보고 경로를 고르는 새 규칙은 만들지 않았다.**",
       "## 같은 사진에서 얻거나 잃은 것",
       f"신규 3편에서 0.4.33의 R3 대비 재현율 차이는 {delta_ci(curr['vs_initial']['recall'])}%p, 약경계는 {delta_ci(curr['vs_initial']['weak_recall'])}%p였다. 정밀도 차이는 {delta_ci(curr['vs_initial']['precision'])}%p였다. 검수 선 {curr['sums']['reference']:,}화소에서 누락은 {base['sums']['missed']:,}개에서 {curr['sums']['missed']:,}개로, 과검출은 {base['sums']['extra']:,}개에서 {curr['sums']['extra']:,}개로 변했다. 화소 수는 구역 합계이고 위의 비율은 논문별 평균이다.",
       table(["자료","논문","경계 px","약경계 px","R3","0.4.33","차이","과검출 증감","누락 증감"],details,2),
       f"가장 크게 하락한 [논문](https://doi.org/{largest})을 제외하면 다른 두 편의 평균 차이는 {delta(abstain)}점이었다. 한 편을 뺀 평균의 범위도 아래와 같다. 3개 출처의 재표집 결과는 가능한 조합이 매우 적어 정밀도가 제한된다.",
       table(["자료","ΔF1 [95%]","개선 출처 수","한 편 제외 최저","한 편 제외 최고"],forecasts),
       "## 판독과 경계 정의를 확인한 결과",
       *tables,
       "‘판독 1차’는 추가 공개 자료에서 추론 전에 확정한 원래 판독선의 재검토 전 상태를 같은 유효 범위에 적용한 참고값이다. 두 번의 판독은 한 검수자가 했고 전문가 간 차이를 나타내지 않는다. 7편 회귀에서는 해당 기록을 만들지 않았다. 모든 정식 순위와 주 결정은 기존 확정 마스크를 그대로 사용한다.",
       "공개 자료의 장비, 저자, 시료와 시야 범위가 완전히 독립적인지 확인하지 못했다. 회귀와 추가 자료를 합쳐 순위를 만들거나, 특정 장비가 원인이라고 결론 내리거나, 이번 결과로 배포본을 자동 교체하지 않는다.",
       "[새 사진 비교](../../../target/cu-study/reports/0.4.37-extra.html) · [원자료](../../../target/cu-study/reports/0.4.37-source-check.csv) · [점쌍 대조](CONTACTS.md) · [기기 변화](STABILITY.md)"]
    save(HERE/"v37/SOURCES.md",text)
    save_csv(REP/"0.4.37-source-check.csv",data)
    put(REVIEW/"sources-checked.json",dict(token=token,inputs=signature([REVIEW/"assessed.json",REVIEW/"recount.json",
               REG/"reference.json",Path(__file__).resolve()]),aliased=align,comparisons=comps,effects=shift))
    print("Compared six archived label maps to R3, integer mismatches",sum(v["diff"]for v in align.values()))
    print("R3 to 33",delta_ci(old),delta_ci(x),delta(abstain),flush=True)


if __name__=="__main__":main()
