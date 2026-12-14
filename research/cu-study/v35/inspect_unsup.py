"""Contrast-difference, over-cut and review-burden diagnostics. Uses stored development proposals only."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from viewer import *
from scipy import ndimage as ndi
from collections import defaultdict

D=OUT/"v35/unlabeled"
N={"intensity":"밝기 K-means","mixture":"가우스 혼합","texture":"질감 K-means","slic":"SLIC",
   "spectral":"스펙트럼 군집","watershed":"유역분할","graph":"그래프 분할","masked":"복원 특징 군집"}


def count(y,a):
    g,t,v,_=a
    counts=np.zeros((4,2),np.int64)
    remote=ndi.distance_transform_edt(~t.astype(bool))>5
    for rot in (False,True):
        gray,mark,valid,ids,safe=[x.T if rot else x for x in (g,t,v,y,remote)]
        kernel=np.ones((1,7),"u1")
        ok=ndi.binary_erosion(valid,structure=kernel)[:,3:-3]
        hits=ndi.convolve(mark,kernel,mode="constant")[:,3:-3]
        crossing=ok&(hits==1)&(mark[:,3:-3]>0)
        inside=ok&(hits==0)&safe[:,3:-3]
        split=ids[:,:-6]!=ids[:,6:]
        contrast=np.abs(gray[:,:-6].astype("i2")-gray[:,6:].astype("i2"))
        choices=(crossing,crossing&(contrast<=8),inside,inside&(contrast>=20))
        for i,ref in enumerate(choices):
            counts[i]+=[(split&ref).sum(),ref.sum()]
    return counts


def scan(complete=True):
    methods=list(N) if complete else list(N)[:-1]
    a=np.load(DATA/"tune.npy",allow_pickle=False)
    ix=get(DATA/"index.json")["tune"]
    summary={}
    data={}
    inputs=signature([HERE/"v35/inspect_unsup.py",HERE/"v35/unlabeled-interpretation.md"])
    for m in methods:
        folder=D/m
        info=get(folder/"dev.json")
        checked(info["outputs"])
        inputs[(folder/"dev.json").as_posix()]=sha(folder/"dev.json")
        proposals=np.load(folder/"normal.npy",allow_pickle=False)
        matches=np.array([count(y,z) for y,z in zip(proposals,a,strict=True)])
        labels=["separate","close_separate","cut","texture_cut"]
        def aggregate(groups):
            result={}
            for k,(x,n) in zip(labels,groups.sum(0),strict=True):
                result[k]=dict(value=float(x/n) if n else None,stopped=int(x),n=int(n))
            return result
        by_doi={}
        for doi in sorted(set(r["doi"] for r in ix)):
            by_doi[doi]=aggregate(matches[[r["doi"]==doi for r in ix]])
        normal=info["dev"]["normal"]
        summary[m]=dict(normal=normal["macro"],edit=normal["edit_ratio"],noise=info["dev"]["noise"]["macro"],
            slope=info["dev"]["slope"]["macro"],counts=aggregate(matches),papers=by_doi,
            median_ms=float(np.median(normal["seconds"])*1000),
            stability=float(np.mean([r["stability"] for r in info["support"]])),
            regions=float(np.median([r["pieces"] for r in info["support"]])),
            fragment=sum(r["under32"] for r in info["support"])/sum(r["pieces"] for r in info["support"]))
        data[m]=(info,proposals)
        print(m,round(normal["macro"]["f1"],4),
              {k:(round(r["value"],3) if r["n"] else None,r["n"])for k,r in summary[m]["counts"].items() if k in ("close_separate","texture_cut")},flush=True)
    if complete:
        doc=get(D/"summary.json")
        put(D/"details.json",dict(inputs=inputs,rows=summary,ranking=doc["ranking"]))
        report(summary,doc["ranking"],data,a,ix)
    return summary


def report(q,order,data,a,ix):
    top=order[0]
    leader=max(order,key=lambda m:q[m]["normal"]["f1"])
    def match(m,k):
        r=q[m]["counts"][k]
        return f"{pct(r['value'])} ({r['stopped']:,}/{r['n']:,})"
    def core(m):
        r=q[m]
        return [N[m],*marks(r["normal"]),pct(r["noise"]["f1"]),pct(r["slope"]["f1"]),fmt(r["edit"]),fmt(r["median_ms"],1)]
    keys=["방법","F1","정밀도","재현율","약경계","일대일","잡음 F1","기울기 F1","수정량 비","타일 ms"]
    pkeys=["방법","분리 %","저대비 양측 분리 %","내부 절단 %","고대비 내부 절단 %"]
    pvalues=[[N[m],*[match(m,k) for k in ("separate","close_separate","cut","texture_cut")]] for m in order]
    skeys=["방법","구역 중앙값","32 px² 미만 %","밝기 변화 일치 %"]
    svalues=[[N[m],fmt(q[m]["regions"],1),pct(q[m]["fragment"]),pct(q[m]["stability"])] for m in order]
    lead=f"경계 F1이 가장 높은 방법은 {N[leader]}({pct(q[leader]['normal']['f1'])}점)였다. 약경계와 일대일 비교를 포함한 종합 순위 1위는 {N[top]}이었다."
    text=["# 0.4.35 비지도 분할과 검수 부담",lead,
          "검증 2편 24타일에서 어떤 정답도 해당 알고리즘의 입력으로 주지 않았다. 앞서 정한 설정으로 각 192 px 구역을 독립적으로 처리했다. 복원 특징은 Cu 사진에 가림 복원만 적용한 Hybrid의 세 번째 단계다. 선별에는 검증 자료만 사용한다.",
          table(keys,[core(m) for m in order]),
          "잡음은 8비트 표준편차 8, 기울기는 가로 밝기 기울기 ±35다. 수정량 비는 유효한 예측과 정답 선의 배타적 차이 화소 수를 정답 선 화소 수로 나눈 값이다. 위치가 1 px만 달라도 두 화소로 센다. CPU 시간에는 최초 모델 로드와 파일 입출력이 없다. 다른 훈련과 동시에 얻은 참고치다.",
          "## 밝기 차이와 잘못된 분할",table(pkeys,pvalues),
          "검수 선이 양 끝 사이의 중앙 1 px에 있는 구간과 선에서 떨어진 내부 구간을 구분했다. 끝점 밝기 차 8 이하의 분리율은 높을수록, 20 이상인 내부 절단율은 낮을수록 좋다. 같은 타일에서 겹치는 구간이 많아 독립 시료 수로 셀 수 없다.",
          "## 정답을 주지 않은 추가 타일 178개",table(skeys,svalues),
          "같은 영상의 밝기 기울기를 바꿨을 때 제안 경계끼리 얼마나 겹치는지 측정했다. 같은 잘못을 반복해도 이 값은 높을 수 있다. 작은 조각 수는 32화소 미만인 제안 ID의 비율이며 실제 작은 결정립 수가 아니다.",
          "## 활용 범위",
          "후보 구역을 제시하고 빠진 경계와 덧그은 선을 실제 사람이 수정하는 비교 시험이 남았다. 자동 제안에 걸리는 시간과 수동 검수 시간을 같은 시야에서 따로 재야 한다. 불확실 영역에 임시 라벨을 덮어씌우거나 전체 정답으로 확정하지 않는다. [설정](unlabeled-plan.md)과 [추가 판독](unlabeled-interpretation.md)을 참조한다."]
    save(HERE/"v35/UNLABELED.md",text)
    fields=[]
    for i,(img,e,v,w) in enumerate(a):
        rect=(0,0,192,192)
        f=dict(raw=img,truth=e>0,valid=v>0,weak=w>0)
        item=raw_item(f,rect,f"검증 타일 {i+1:02d} · {ix[i]['key']}",ix[i]["doi"],
                  "타일별 F1입니다. 이 화면의 각 시야는 한 타일입니다. 정답에는 실물 번호가 없습니다.")
        for m in order:
            report,ids=data[m]
            r=report["dev"]["normal"]["fields"][i]
            assert r["key"]==ix[i]["tile"]
            append_panel(item,rect,N[m],"F1 "+pct(r["f1"]),panel_map(f,ids[i]),focus=m==top)
        fields.append(item)
    metrics={}
    for k,n in zip(["f1","precision","recall","weak_recall","unique"],keys[1:6],strict=True):
        metrics[k]=metric(n,"점 / 100" if k in ("f1","unique") else "%","지표는 논문 평균이며 일대일 F1은 검증 타일 평균입니다.")
    metrics["noise"]=metric("잡음 추가 시 F1","점 / 100","같은 원본에 표준편차 8의 잡음을 더했습니다.")
    metrics["slope"]=metric("밝기 변화 시 F1","점 / 100","영상 왼쪽부터 오른쪽까지 밝기 차이를 추가했습니다.")
    metrics["texture_cut"]=metric("내부 절단율","%","내부 밝기 차가 20 이상인 구간에서 잘못 자른 비율입니다. 작을수록 좋습니다.",100,True)
    series=[]
    for m in order:
        vals={k:[100*q[m]["normal"][k]] for k in list(metrics)[:5]}
        for k in ("noise","slope"):vals[k]=[100*q[m][k]["f1"]]
        vals["texture_cut"]=[100*q[m]["counts"]["texture_cut"]["value"]]
        series.append(dict(label=N[m],mark="target" if m==top else "",values=vals))
    info=render(REPORT/"0.4.35-unlabeled.html",dict(metrics=metrics,scores=series,items=fields),
        version="0.4.35  /  비지도",scope="검증 24타일 · 별도 미표시 178타일",
        title="라벨 없이 찾은 경계",lead=f"약경계와 일대일 지표를 포함한 종합 순위 1위는 {N[top]}입니다. 밝기가 비슷한 양쪽을 얼마나 잘 가르는지, 내부 무늬를 경계로 잘못 나누는지 살펴보세요.",
        focus="가장 높은 검증 F1",value=pct(q[leader]["normal"]["f1"])+"점",base=N[leader],
        charthead="같은 타일에서 비교한 8개 방법",chartnote="고정한 조건으로 각 타일을 독립적으로 분할했습니다.",
        details=details("전체 검증 지표",grid(keys,[core(m)for m in order]))+details("대비에 따른 분리와 절단",grid(pkeys,pvalues))+details("정답이 없는 타일에서의 일치도",grid(skeys,svalues)),
        choice="모든 검증 타일을 기존 자료 순서로 실었습니다. 점수는 개별 타일 기준입니다.",
        method=bullets(text[2],text[4],text[7],text[10],"원본과 검수 표시는 공개 자료의 위치에 맞춰 겹쳤습니다. Huang 외 및 Lee 외의 저작물을 CC BY 4.0에 따라 사용했습니다. 각 그림 위에 원 논문 DOI를 표시합니다."))
    put(D/"view.json",info)


if __name__=="__main__":scan("--precheck" not in sys.argv)
