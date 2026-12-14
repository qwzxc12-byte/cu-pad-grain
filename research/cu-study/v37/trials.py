"""Collapse the post-lock full-field replays by prespecified experiment, never by test rank."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37.contrasts import *
from v35 import analysis as v35
from tables import name as archname
from itertools import product
from collections import Counter
from statistics import median
from functools import lru_cache
import re

REPORT=OUT/"reports"
METRICS=(*MET,"quality")
CHECK=("f1","precision","weak_recall","unique")
PHOTO_LABEL={"A":"경계만","B":"내부","C":"거리","D":"선 통과","E":"거리와 통과","G":"예상 오차","V":"약한 선"}
MEASURES=["F1","정밀도","재현율","약경계","일대일"]


def labels(k):
    if k.startswith("photo-"):return "Hybrid V36 · "+PHOTO_LABEL[k.split("-")[1]]
    if re.fullmatch(r"\w+-r[01]",k):
        model,r=k.split("-r")
        return archname(model)+(" 0.0006"if r=="0"else " 0.0015")
    mode,arm,budget,_=k.split("-")
    return " · ".join((v35.arch_name(mode),v35.LABEL[arm],budget[1:]+"%"))


def read_records(partial=False):
    book,token=locked()
    if not partial:
        marker=get(REG/"complete.json")
        assert marker["token"]==token and len(marker["files"])==243
        checked(marker["files"])
    grouped=defaultdict(list)
    table1=[]
    table2=[]
    field_rows=[]
    cohort=old()["cu33"]
    paths=[]
    for k,rec in book["regression"].items():
        path=IDX/(k+".json")
        if not path.exists() and partial:continue
        check=get(path)
        assert check["job"]==rec
        checked(check["inputs"])
        main=get(REG/"models"/k/"summary.json")
        current=main["spec"]if rec["stage"]==36 else main
        assert current["token"]==token and current["model"]==rec["sha"]
        if not partial:checked(main["files"])
        detail=dict(id=k,group=rec["group"],stage=rec["stage"],seed=rec["seed"],cut=rec["cut"])
        if rec["stage"]==36:
            durations=main["results"]["primary"]["times"]
            peak=main["gpu_mib"];rss=main["process_mib"];load=main["load"]
            errors=main["events"]
        else:
            durations=[m["total"]for m in main["speed"].values()]
            peak=main["peak_mib"];rss=main["rss_mib"];load=main["load_s"]
            errors=main["history"]
        assert len(durations)==14
        table2.append(dict(**detail,model=rec["sha"],time_start=main["started"],time_end=main.get("ended",main.get("finished")),
              load_s=load,gpu_mib=peak,process_mib=rss,median_forward_and_post_s=median(durations),total_s=sum(durations),events=len(errors)))
        for variant,q in check["results"].items():
            macro=recompute(q,14)
            aligned([q,cohort])
            table1.append(dict(**detail,condition=variant,**macro))
            for f in q["fields"]:
                entry=derive([f])
                field_rows.append(dict(**detail,condition=variant,key=f["key"],doi=f["doi"],tiles=f["tiles"],
                          predicted=f["counts"][1],correct_prediction=f["counts"][0],ref=f["counts"][3],ref_hit=f["counts"][2],
                          weak=f["counts"][5],weak_hit=f["counts"][4],valid=f["counts"][6],**entry))
        grouped[rec["group"]].append(check)
        paths.append(path)
    groups={}
    for g,rr in grouped.items():
        rr.sort(key=lambda q:q["job"]["seed"])
        if len(rr)<3 and partial:continue
        assert [r["job"]["seed"]for r in rr]==list(SEEDS)
        groups[g]=dict(stage=rr[0]["job"]["stage"],name=labels(g),ids=[r["job"]["name"]for r in rr],
            cuts=[r["job"]["cut"]for r in rr],primary=[r["results"]["primary"]for r in rr])
        for c in ("raw","common","add","pair","mix"):
            vs=[r["results"][c]for r in rr if c in r["results"]]
            if vs:groups[g][c]=vs
    if not partial:
        assert len(table1)==520 and len(table2)==243 and len(groups)==81 and len(field_rows)==7280
        assert Counter(x["stage"]for x in groups.values())=={34:9,35:65,36:7}
        save_csv(REPORT/"0.4.37-scores.csv",table1)
        save_csv(REPORT/"0.4.37-fields.csv",field_rows)
        save_csv(REPORT/"0.4.37-costs.csv",table2)
    print("Verified",len(table1),"conditions",len(groups),"groups",len(field_rows),"fields",flush=True)
    return groups


def summary(groups):
    baseline=old()["cu33"]
    values={}
    csv=[]
    for tag,r in groups.items():
        row={"label":r["name"],"stage":r["stage"],"cuts":r["cuts"]}
        for c in ("primary","raw","common","pair","mix","add"):
            if c not in r:continue
            scores=r[c]
            metrics=(*CORE,"quality")if c=="raw"else METRICS
            values0=describe_group(scores,metrics)
            h=paired(scores,baseline)
            entry=dict(method=tag,stage=r["stage"],label=r["name"],condition=c,n=len(scores),**{k+"_"+a:v[a]for k,v in values0.items()for a in ("mean","sd")},
                     contrast=h["delta"],lo=h["ci"][0],hi=h["ci"][1])
            csv.append(entry)
            row[c]=dict(stats=values0,vs33=h)
        values[tag]=row
    save_csv(REPORT/"0.4.37-groups.csv",csv)
    return values


def series(rows,key):
    return [r["macro"][key]for r in rows]


def cells(rows,keys=CORE,detail=("f1","weak_recall")):
    return [spread(series(rows,k))if k in detail else pct(mean(series(rows,k)))for k in keys]


def compare_arch(gs):
    tuned=get(V34/"summary.json")["rows"]
    common=get(V34/"matched.json")["rows"]
    matched=[]
    best=[]
    transitions=[]
    saved={}
    pairs=[]
    results={}
    for model,g in tuned.items():
        gname=g["ids"][0].rsplit("-s",1)[0]
        direct=gs[gname]
        share=gs[model+"-r0"]
        assert sorted(direct["ids"])==sorted(g["ids"])
        assert sorted(share["ids"])==sorted(q["id"]for q in common[model])
        saved[model]=gname
        for c,arm,table0,left in [("common",share,matched,[archname(model)]),("primary",direct,best,[archname(model),g["rate"]])]:
            p=arm[c]
            ds=gs["ds-r0"][c]
            delta_ds=paired(p,ds)
            table0.append([*left,*cells(p),delta_ci(delta_ds)])
            results[model+"-"+c]=dict(relative=delta_ds,stats=describe_group(p))
        d=direct["primary"]
        raw=direct["raw"]
        transitions.append([archname(model),*[spread(series(q,"f1"))for q in (raw,d)],pct(mean(series(d,"f1_1"))),
                  fmt(mean(series(d,"distance_px"))),fmt(mean(series(d,"p95_distance_px"))),
                  " · ".join(pct(v)for v in series(d,"f1"))])
        if "pair"in direct:
            p=direct["pair"][0]
            u=d[0]
            pairs.append([archname(model),pct(u["macro"]["f1"]),*cells([p]),delta_ci(paired(p,u)),delta_ci(paired(p,old()["cu33"]))])
    ranks={x:sorted(tuned,key=lambda m:-results[m+"-"+x]["stats"]["f1"]["mean"])for x in ("common","primary")}
    b,c=ranks["common"][0],ranks["primary"][0]
    doc=["# 같은 실제 사진에서 구조를 바꾼 효과",
       f"7편 회귀 사진에서 공통 학습률과 문턱을 적용했을 때 최고점은 {archname(b)}의 {pct(results[b+'-common']['stats']['f1']['mean'])}점이었다. 같은 수의 설정을 탐색한 뒤에는 {archname(c)}의 {pct(results[c+'-primary']['stats']['f1']['mean'])}점이 가장 높았다. 각 학습의 실제 사진 검증에서 고른 설정을 유지했다.",
       "세 시드 평균과 표본 표준편차다. 비교 조건을 고정한 후 시험한 결과이며, 여기서 앞선 모델로 다시 선택하지 않는다. 같은 논문에서 시드 점수를 먼저 평균해 DS와 짝지은 뒤 7편을 10,000회 복원추출했다. 촬영 장치와 연구 집단 전체에 대한 신뢰도는 아니다.",
       "## 0.0006 학습률과 0.30 문턱을 공통 적용",table(["구조",*MEASURES,"DS 대비 F1 [95%]"],matched),
       "## 동일 예산으로 고른 학습률과 문턱",table(["구조","학습률",*MEASURES,"DS 대비 F1 [95%]"],best),
       "## 원시 선과 처리 후 선",
       "원시는 확률 0.5 이상을 세선화한 진단이다. 유역분할의 비교 문턱은 검증에서 결정했다. 두 칸의 차이는 후처리와 문턱이 함께 달라지는 효과다. 1 px F1과 거리 두 열은 유역분할 후 성능이다.",
       table(["구조","원시 F1","유역분할 F1","1 px F1","평균 거리 px","95% 거리 px","시드별 F1"],transitions),
       "## 영역 쌍 분류기로 바꾼 첫 시드",
       "같은 원시 확률을 입력했다. DS U-Net의 과거 출력에 맞춰진 R3 병합기를 세 모델에 그대로 붙인 추가 비교다. 이 결과는 세 시드 평균이 아니다. 기존 배포 계열의 0.4.33에는 국소 경계 검출기도 포함된다.",
       table(["구조","유역분할",*MEASURES,"처리 차이 [95%]","0.4.33 대비 [95%]"],pairs),
       "[구조와 사양](../v34/RESULTS.md) · [시드별 전체 결과](../../../target/cu-study/reports/0.4.37-scores.csv) · [처리 비용](../../../target/cu-study/reports/0.4.37-costs.csv)"]
    save(HERE/"v37/ARCHITECTURE.md",doc)
    return dict(comparisons=results,ranking=ranks,groups=saved)


def benefit(gs):
    doc=get(V35/"comparison.json")["budgets"]
    support=[]
    info=[]
    for v in doc["rows"]:
        k=v["key"]
        r=gs[k]["primary"]
        same=gs[v35.ident(v["arch"],"supervised",v["pct"])]["primary"]
        standard=gs[v35.ident(v["arch"],"supervised",100)]["primary"]
        dif=paired(r,same)
        comp=paired(r,standard)
        result=describe_group(r,CORE)
        match=v35.pass_labels({k:mean(series(r,k))for k in CHECK},{k:mean(series(standard,k))for k in CHECK})
        support.append({**{i:v[i]for i in ["arch","mode","pct","labels","sources","n_fields","key"]},
          "dev_pass":v["pass_both"],"test_pass":match,"joint":match and v["pass_both"],"stats":result,"same":dif,"entire":comp})
        yes=lambda v:"충족"if v else "미달"
        info.append([v35.arch_name(v["arch"]),v35.LABEL[v["mode"]],f"{v['pct']}%",v["labels"],v["n_fields"],
           *cells(r,("f1","precision","weak_recall","unique")),delta_ci(dif),delta_ci(comp),yes(v["pass_both"]),yes(match)])
    assert len(info)==30
    rows=[]
    census=[]
    for a,m in product(("ds","hybrid"),v35.LEARN):
        vals=[v for v in support if v["arch"]==a and v["mode"]==m]
        dev=[p for p in vals if p["dev_pass"]]
        joint=[p for p in vals if p["joint"]]
        lowest=min(dev,key=lambda x:x["pct"])if dev else None
        q=next(p for p in vals if p["pct"]==25)
        census.append(dict(arch=a,mode=m,low=lowest["pct"]if lowest else None,low_pass=lowest["test_pass"]if lowest else None,
                            both=[p["pct"]for p in joint]))
        rows.append([v35.arch_name(a),v35.LABEL[m],str(lowest["pct"])+"%"if lowest else "—",
                   ("충족"if lowest["test_pass"]else "미달")if lowest else "—",
                   " · ".join(str(p["pct"])+"%"for p in joint)or"—",pct(q["stats"]["f1"]["mean"]),delta_ci(q["entire"])])
    text=["# 라벨량과 일반화",
       "개발 자료에서 먼저 정한 허용 범위와 실제 사진 회귀에서의 유지 여부를 나란히 놓았다. 각 구조의 100% 지도 대비 경계와 일대일 F1 하락 1점 이내, 정밀도·약경계 재현율 하락 2%p 이내가 네 조건이다. 실제 인건비 절감은 측정하지 않았다.",
       table(["구조","방법","개발 최저","그 비율 회귀","개발·회귀 모두 충족","25% F1","25% 대 전체 [95%]"],rows,2),
       "개발은 검증 타일과 전체 검증 시야 모두의 통과를 요구했다. 회귀 열은 새로 7편에서 같은 네 조건을 확인한 결과다. 양쪽을 만족한 비율을 전부 표시하되 이 표로 새로운 라벨 예산을 추천하지 않는다. 검증에 필요한 24타일과 미표시 자료의 검수·수집 비용은 따로 남는다.",
       "## 비율별 3시드 결과",table(["구조","방법","라벨","타일","시야","F1","정밀도","약경계","일대일","동일량 지도 대비 [95%]","전체 지도 대비 [95%]","개발","회귀"],info,2),
       "평균 ± 시드 표준편차와 7편 논문별 95% 쌍체 재표집 구간을 구분한다. 같은 논문 안에서 3시드 성능을 먼저 평균했다. 약경계가 많은 타일의 비중이 자료 구성마다 다르고, 한 원본의 반복 노출 수는 라벨량에 따라 달라진다. [같은 25%의 구성 차이](../v35/COMPOSITION.md)와 [반복 표집량](../v35/TRANSFER.md)을 함께 봐야 한다.",
       "[개발 비교](../v35/RESULTS.md) · [시험 원수치](../../../target/cu-study/reports/0.4.37-groups.csv)"]
    save(HERE/"v37/BUDGET.md",text)
    return dict(rows=support,low=census)


def methods(gs):
    families=get(V35/"fields/summary.json")["groups"]
    parts=[]
    result={}
    rows=[]
    for k in sorted(families):
        r=gs[k]
        desc=get(Path(get(IDX/(r["ids"][0]+".json"))["job"]["path"])/"run.json")["cfg"]
        arch=desc["arch"]
        mode=desc["mode"]
        b=v35.ident(arch,"supervised",desc["pct"])
        ctrl=gs[b]["primary"]
        primary=r["primary"]
        delta=pairset(primary,ctrl,CHECK)
        result[k]=dict(vs=b,diffs=delta)
        rows.append([v35.arch_name(arch),v35.LABEL[mode],str(desc["pct"])+"%",pct(families[k]["primary"]["mean"]["f1"]),
                     *cells(primary,("f1","precision","weak_recall","unique")),delta_ci(delta["f1"]),delta_ci(delta["weak_recall"],"weak_recall")])
        if desc["pct"]==100:
            parts.append([v35.arch_name(arch),v35.LABEL[mode],spread(series(r["raw"],"f1")),spread(series(primary,"f1")),
                *[pct(mean(series(primary,key)))for key in ("f1_1","strong_recall")],
                fmt(mean(series(primary,"distance_px"))),fmt(mean(series(primary,"p95_distance_px")))])
    same=[k for k in families if "-p100-"in k]
    leader=max(same,key=lambda k:mean(series(gs[k]["primary"],"f1")))
    best=gs[leader]
    add=gs["photo-V"]["add"]
    alt=gs[SINGLE["pseudo"][1].rsplit("-s",1)[0]]["mix"]
    control=old()["cu33"]
    table36=[]
    for m,v in PHOTO_LABEL.items():
        z=gs["photo-"+m]
        table36.append([m,v,spread(series(z["common"],"f1")),*cells(z["primary"],("f1","precision","weak_recall","unique")),
                         delta_ci(paired(z["primary"],gs["photo-A"]["primary"]))])
    projection=[]
    for k,r in [("0.4.33",[control]),("임시 라벨 결합",alt),("V 단독",gs["photo-V"]["primary"][:1]),
                ("V 보강",add[:1]),("V 보강 평균",add)]:
        projection.append([k,*cells(r),delta_ci(paired(r,control))])
    note=["# 실제 사진에서 비교한 학습 방식",
       f"모든 감독 라벨을 허용한 0.4.35의 정식 조건 중 {best['name']}의 시야 F1 평균이 {pct(mean(series(best['primary'],'f1')))}점으로 가장 높았다. 여기에는 합성 전용의 100% 실사 라벨 허용 대조도 포함하지만, 합성 전용의 최적화에는 실사 정답을 사용하지 않았다. 고정 제품 후보와 가장 높은 관측값을 구분한다.",
       "## 단독 분할과 영역 병합을 적용한 조합",table(["방법",*MEASURES,"기존 대비 F1 [95%]"],projection),
       "단독은 유역분할, 결합은 기존 R3 영역 쌍 병합이다. 임시 라벨 결합은 첫 시드의 75대25, V 보강은 양의 차이 25%다. 0.4.33·단일 결과에는 시드 표준편차가 없다. 결합의 향상에 들어 있는 기존 가중치 효과를 분리하기 위해 단독 열을 함께 둔다.",
       "## 0.4.36의 보이는 선 보조 과제",table(["조건","목표","공통 F1","선정 F1","정밀도","약경계","일대일","경계 단독 대비 [95%]"],table36),
       "## 0.4.35의 65조건과 195개 학습",
       "같은 구조와 라벨 수의 지도학습을 기준으로 3시드 평균 차이와 논문별 95% 구간을 냈다. 계수 조정, 보조 손실과 합성 비율은 검증에서 고정했다. 100%는 타일 예산이다. 혼합 방법은 지도 타일의 일부 노출을 합성으로 바꿨다. ECD나 실제 과병합의 정확도는 이 선 마스크로 구할 수 없다.",
       table(["구조","학습","예산","검증 F1","회귀 F1","정밀도","약경계","일대일","F1 차이 [95%]","약경계 차이 [95%]"],rows,2),
       "## 100% 예산의 다른 지표",
       "원시는 0.5 이상 세선화, 분할은 각 학습의 선택 문턱을 적용한 유역분할이다. 평균 거리와 95백분위 거리는 px다. 지표 계산법이 달라 수치 차이를 순수 후처리 이득으로 볼 수 없다.",
       table(["구조","목표","원시 F1","분할 F1","1 px","강경계","평균 거리","95% 거리"],parts,2),
       "[수량별 유지 여부](BUDGET.md) · [비지도](UNSUPERVISED.md) · [개발 단계](../v35/RESULTS.md) · [모든 시드](../../../target/cu-study/reports/0.4.37-scores.csv)"]
    save(HERE/"v37/LEARNING.md",note)
    return dict(families=result,highest=leader)


def main():
    partial="--check"in sys.argv
    gs=read_records(partial)
    if partial:return
    a=summary(gs)
    b=compare_arch(gs)
    c=benefit(gs)
    d=methods(gs)
    put(REG/"groups.json",dict(token=sha(LOCK),groups=a,architecture=b,budgets=c,methods=d,
          inputs=signature([Path(__file__).resolve(),HERE/"v37/contrasts.py",REG/"complete.json",REG/"reference.json"])))
    print(b["ranking"],c["low"],d["highest"],flush=True)

if __name__=="__main__":main()
