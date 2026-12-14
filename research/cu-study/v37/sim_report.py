"""Simulated test audit. Explicit case metadata, paired inference costs, and physical units."""
from pathlib import Path
import sys,os
os.environ["CUDA_VISIBLE_DEVICES"]="-1"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37.simulation import (SYN,VINTAGE,REFITS,BASE36,version_paths,arm_rows,options,name36,cases,vintage_dir)
from v37.contrasts import *
from v36.report import TITLES
from v36.separate import statistics_for
from v36.development import failures,measure_error
from v36.upper import totals
from bench import compare_sim
from tiny import combine
from diagnose_size import bands_table,measure_table,csv_export,paired_tiny
from statistics import median
from itertools import product
from collections import Counter

LABEL={**TITLES,**NAMES_REAL,"E-refit":"E 분류기 재학습","T-refit":"T 분류기 재학습",
       "T-second":"T 분리 보강 · 두 번째","T-third":"T 분리 보강 · 세 번째"}
NAMES={"original":"기존 첫 시험","second":"기존 두 번째 시험","fresh":"고정 후 새 시험"}
OPERATING=("cu33","v36","T-protect","E-refit","T-refit")
REPEAT=("T-protect","T-second","T-third")
HIGHLIGHT=("r3","cu31","cu32","cu33","v36","A-wall","D-rules","E-rules","E-B2","G-B2","W-B2","T-B2","T-protect","E-refit","T-refit")
K=("final_f1","final_weak_recall","unique_f1","instance_f1_50","pq","count_error","size_error","tiny","merge_excess","split_excess","wasserstein_nm")
HEAD=("경계","약경계","일대일","개체","PQ","개수 오차","중앙 오차","초소형","병합","분할","분포 nm")
COSTS=("area_nm2","mean_nm","weighted_nm","d10_nm","d50_nm","d90_nm","aspect","circularity","boundary_nm","density_um2","whole_d50_nm")
ERRLABEL=("면적","평균","면적가중","D10","D50","D90","장단축비","원형도","경계 길이","밀도","내부 D50")
LEGEND={"preset / clean":"깨끗함","preset / normal":"보통","preset / degraded":"열화",
        "look / equiaxed":"등축형","look / columnar":"주상형","look / nanotwin":"나노쌍정",
        "layout / single":"단일층","layout / bonded":"접합","case / c1":"조건 1","case / c2":"조건 2"}
OUTREP=OUT/"reports"


def unit_name(a,c,s):
    if s==FIRST:return a+"-"+c
    assert a=="T" and c=="protect"
    return REPEAT[SEEDS.index(s)]


def selection(suite,tag):
    if tag in VINTAGE:return vintage_dir(suite,tag),"labels"
    if tag=="v36":return SYN/suite/"anchor","labels"
    if tag.endswith("-refit"):return SYN/suite/"adapted"/tag[0],"labels"
    a,c=tag.split("-")
    if tag in REPEAT:s=SEEDS[REPEAT.index(tag)];c="protect"
    else:s=FIRST
    return SYN/suite/"arms"/name36(a,s),c


def get_rows(suite,tag):
    if tag in VINTAGE:return get(SYN/suite/"base"/(tag+".json"))["rows"]
    if tag=="v36":return get(SYN/suite/"anchor/summary.json")["rows"]
    if tag.endswith("-refit"):return get(SYN/suite/"adapted.json")["results"][tag[0]]["rows"]
    folder,c=selection(suite,tag)
    return arm_rows(folder,c,108)


def deck(suite):
    for label in (*VINTAGE,"v36"):
        src=SYN/suite/("anchor/summary.json"if label=="v36"else "base/"+label+".json")
        obj=get(src)
        checked(obj["files"])
        yield label,obj["rows"],obj["summary"],None
    for k,g in sorted(get(LOCK)["synthetic"].items()):
        root=SYN/suite/"arms"/k
        obj=get(root/"summary.json")
        checked(obj["files"])
        assert obj["spec"]["model"]==g["sha"]
        for op,q in obj["summaries"].items():
            yield unit_name(k.split("-")[1],op,g["seed"]),arm_rows(root,op,108),q,median(obj["elapsed"][op])
    q=get(SYN/suite/"adapted.json");checked(q["files"])
    for t in REFITS:
        x=q["results"][t]
        yield t+"-refit",x["rows"],x["summary"],None


def double_check(table,rows0):
    assert len(rows0)==table["n"]==108
    assert all(len(v["case"])==4 and all(v["case"]) for v in rows0)
    assert set(table["case"])==set(LEGEND)
    a=table["scores"]
    for k in ("final_f1","final_f1_1px","boundary_precision_2px","boundary_recall_2px","unique_f1",
              "final_weak_recall","instance_f1_50","size_error","count_error"):
        valid=[r["metrics"][k]for r in rows0 if r["metrics"][k]is not None]
        close(mean(valid)if valid else None,a[k])
    n=sum(r["info"]["n"]for r in rows0)
    for k in ("merge_excess","split_excess"):
        close(sum(r["info"][k]for r in rows0)/n,a[k])
    totals0=table["instances"]["total"]
    assert totals0["n"]==n
    close(sum(r["tiny"]["all"]["hit"]for r in rows0)/sum(r["tiny"]["all"]["n"]for r in rows0),a["tiny"])
    assert table["tiny_audit"]==combine([r["tiny"]for r in rows0])
    assert statistics_for(rows0)==table


def verify_tables():
    plan,token=locked()
    for key in ("history","complete"):
        index=get(SYN/(key+".json"))
        assert index["token"]==token
        checked(index["outputs"])
    csv=[]
    small={}
    tree={}
    refs={}
    per=[]
    guard={}
    for group in SETS:
        q={}
        baseline=get_rows(group,"cu33")
        table={}
        small[group]={}
        reference=get(SYN/group/"base/cu33.json")["summary"]["scores"]
        for label,rows0,sm,seconds in deck(group):
            double_check(sm,rows0)
            assert [v["id"]for v in rows0]==[v["id"]for v in baseline]
            assert label not in table
            table[label]=sm
            small[group][label]=sm["size"]
            metrics=sm["scores"]
            info=sm["instances"]
            item=dict(suite=group,method=label,name=LABEL[label],**metrics,infer_median_s=seconds)
            for prefix in ("truth","pred","errors","matched_errors","omitted_small"):
                item.update({prefix+"_"+k:v["mean"] for k,v in info[prefix].items()})
            item.update({k:info[k]["mean"] for k in ("instance_precision","instance_recall","ap75","vi_merge","vi_split")})
            item.update({"tiny_"+k:sm["tiny_audit"][k]["recall"] for k in ("edge","interior")})
            item.update({"missing_"+k:q for k,q in sm["missing"].items()})
            csv.append(item)
            for r in rows0:
                # The count error is independently present in both measurement records. Export it once.
                close(r["metrics"]["count_error"],r["info"]["errors"]["count"])
                per.append(dict(suite=group,method=label,id=r["id"],preset=r["case"][0],look=r["case"][1],layout=r["case"][2],
                    setting=r["case"][3],**{k:v for k,v in r["metrics"].items()if v is None or isinstance(v,(int,float))},
                    **{k:v for k,v in r["info"].items()if v is None or isinstance(v,(int,float))},
                    **{k+suffix:v for suffix in ("_truth","_pred","_error")for k,v in r["info"][suffix[1:]if suffix!="_error"else"errors"].items() if (k,suffix)!=("count","_error")},
                    tiny_n=r["tiny"]["all"]["n"],tiny_tp=r["tiny"]["all"]["hit"],interior_n=r["tiny"]["interior"]["n"],interior_hits=r["tiny"]["interior"]["hit"]))
            if label in (*HIGHLIGHT,"T-second","T-third"):
                pair=compare_sim(rows0,baseline)
                for k,v in pair.items():
                    if v["n"]==108 and k in metrics:close(v["value"],metrics[k])
                tn=lambda rows:[dict(id=r["id"],bins=r["tiny"])for r in rows]
                q[label]=dict(paired=pair,tiny=paired_tiny(tn(rows0),tn(baseline)),
                      violations=failures(metrics,reference,sm["missing"]["size_error"]or sm["missing"]["count_error"]))
            if label=="v36":
                anchor=get(SYN/group/"anchor/summary.json")
                kind=Counter(r["route"]for r in anchor["audit"])
                assert sum(kind.values())==108 and kind==Counter(r["trace"]["route"]for r in baseline)
                for b,x,s in zip(baseline,rows0,anchor["audit"],strict=True):
                    if s["route"]=="cu_affinities":
                        assert b["metrics"]==x["metrics"] and b["info"]==x["info"]
                guard[group]=dict(routes=dict(kind),problems=q[label]["violations"],errors=anchor["events"],
                    diff_ids=sum(int(v["id_diff"]or 0)for v in anchor["audit"]),diff_edges=sum(int(v["valid_edge_diff"]or 0)for v in anchor["audit"]))
        assert len(table)==30,len(table)
        tree[group]=table
        refs[group]=q
        print("Summaries and paired differences",group,len(table),guard[group],flush=True)
    assert len(csv)==90 and len(per)==9720
    save_csv(OUTREP/"0.4.37-synthetic.csv",csv)
    save_csv(OUTREP/"0.4.37-synthetic-fields.csv",per)
    csv_export(OUTREP/"0.4.37-size.csv",small)
    return tree,refs,guard


def interval_change(obj):
    # bench.paired stores the interval for the difference separately from the point score.
    if obj["diff"]is None:return "—"
    close(obj["value"]-obj["base"],obj["diff"])
    return delta_ci(dict(delta=obj["diff"],ci=obj["diff_ci"]))


def common_row(data,label):
    v=data[label]["scores"]
    return [LABEL[label],*[fmt(v[k],scale=1 if k=="wasserstein_nm"else 100)for k in K]]


def comparison(tables,pairs,guard):
    title=["# 합성 세 세트의 결정립 측정",
        "실제 사진과 점수를 합산하지 않았다. 최초 두 세트는 여러 차례 본 회귀 자료이고 세 번째 108장은 후보를 동결한 후 생성했다. 모두 같은 생성기를 사용했다. 720장 훈련·18장 검증·324장 시험을 합쳐 1,062개 원본과 ID 배열의 내용과 식별자 중복을 확인했다.",
        "경계 F1은 2 px, 개체는 IoU 0.50 일대일 대응 F1이다. 경계·일대일·개체·PQ는 100점, 약경계와 초소형은 재현율 %, 개수와 중앙 등가원지름은 시야당 절대상대오차의 평균 %, 과병합과 과분할은 검수 참조 100개당 초과 수다. 분포는 개수 기준 1차 Wasserstein 거리다. 작은 것이 좋은 오차와 큰 것이 좋은 점수를 구분한다."]
    main_rows=[]
    for g,v in tables.items():
        old=v["cu33"]["scores"]
        new=v["v36"]["scores"]
        main_rows.append([NAMES[g],guard[g]["routes"].get("cu_affinities",0),guard[g]["routes"].get("cu_microscope",0),
                          pct(old["final_f1"]),pct(new["final_f1"]),pct(new["count_error"]),pct(new["size_error"]),pct(new["tiny"]),
                          "·".join(guard[g]["problems"])or"충족"])
    title+=["## 사전 후보의 실제 경로",table(["시험","연결","현미경","기존 F1","V F1","개수 오차","중앙 오차","초소형","허용 범위"],main_rows),
        "V 보강은 기존 영상 통계로 현미경 경로가 선택될 때만 사용한다. 연결 경로는 기존 번호를 그대로 쓰므로 동일한 결과가 정상이다. 다음 표의 T 보강·분류기 재학습은 분리 성능을 연구하는 대조군이다.",
        f"저장된 제품과 연결 지도를 재구성할 때 세 세트 합산 검수 영역 경계 차이가 {sum(v['diff_edges']for v in guard.values())}화소였다. 실제 후보 판정은 저장된 원래 제품 결과를 사용했다."]
    for g,v in tables.items():
        title+=["## "+NAMES[g],table(["방법",*HEAD],[common_row(v,k)for k in HIGHLIGHT])]
        rows0=[]
        for k in ("cu32","T-protect","E-refit","T-refit"):
            diff=pairs[g][k]["paired"]
            rows0.append([LABEL[k],*[interval_change(diff[x])for x in ("final_f1","instance_f1_50","count_error","size_error","tiny")]])
        title+=[table(["기존 0.4.33과 차이","경계","개체","개수 오차","중앙 오차","초소형"],rows0),
                "차이는 새 행에서 0.4.33을 뺀 값이다. 대괄호는 같은 합성 시야 108개를 한 단위로 10,000회 복원추출한 95% 구간이다. 절대 오차의 차이가 음수이면 개선이다."]
    repeat=[]
    for g,v in tables.items():
        s=[v[k]["scores"]for k in REPEAT]
        repeat.append([NAMES[g],*[spread([z[k]for z in s])for k in ("final_f1","instance_f1_50","count_error","size_error","tiny","merge_excess","split_excess")]])
    title+=["## T 분리 보강의 반복성",
        table(["시험","경계","개체","개수 오차","중앙 오차","초소형","병합","분할"],repeat),
        "같은 시야의 세 시드 평균과 표본 표준편차다. 앞 표는 주 비교로 지정한 첫 시드다. 재학습한 영역 분류기는 첫 시드 보조 결과이므로 새 제품 후보로 바꾸지 않는다.",
        "## 새 시험의 모든 보조 조합",table(["방법",*HEAD],[common_row(tables["fresh"],t)for t in tables["fresh"]]),
        "[물리량과 크기별 점검](MEASUREMENT.md) · [초기 구역 한계](SMALL.md) · [90개 결과](../../../target/cu-study/reports/0.4.37-synthetic.csv) · [9,720개 시야별 수치](../../../target/cu-study/reports/0.4.37-synthetic-fields.csv) · [오프라인 화면](../../../target/cu-study/reports/0.4.37-sim.html)"]
    save(HERE/"v37/SYNTHETIC.md",title)


def measurement(tables):
    content=["# 크기·형상·분포 측정 확인",
        "아래 결과의 물리 단위는 생성 시 제공한 가로 및 세로 화소 크기에 근거한다. 시야에 일부만 보이는 개체를 포함하되 검수 밖 면적은 더하지 않는다. 마지막 열의 내부 D50은 영역 끝에서 잘린 대상을 양쪽에서 각각 제외한다. 실제 사진에 이 절대값을 적용하지 않는다."]
    models=("r3","cu32","cu33","T-protect","T-refit")
    raw=[]
    unit_cols=("count","area_nm2","mean_nm","weighted_nm","d10_nm","d50_nm","d90_nm","aspect","circularity","boundary_nm","density_um2")
    for g,t in tables.items():
        lines=[]
        measures=[]
        for k in models:
            info=t[k]["instances"]
            lines.append([LABEL[k],*[pct(info["errors"][m]["mean"])for m in COSTS]])
            measures.append([LABEL[k],*[pct(info[m]["mean"])for m in ("instance_precision","instance_recall","instance_f1","matched_iou","ap50","ap","pq")],
                  fmt(info["ari"]["mean"],3),fmt(info["vi"]["mean"],3),pct(info["matched_errors"]["ecd"]["mean"]),info["errors"]["d50_nm"]["missing"]])
        content+=["## "+NAMES[g],table(["방법",*ERRLABEL],lines),
          "각 열은 시야별 절대상대오차의 평균 %다. 면적은 개별 영역 면적의 시야 평균, 평균·면적가중은 등가원지름, D10~90은 개수 기준 지름 분위수다. 밀도는 유효 µm²당 개수다. 원형도와 장단축비는 화소의 길이를 각 축에 맞춘 결과다.",
          table(["방법","정밀도","재현율","F1","대응 IoU","AP50*","AP*","PQ","ARI","VI bit","대응 ECD 오차","D50 결측"],measures)]
        for k in ("cu33","T-protect","T-refit"):
            rec=t[k]["instances"]
            if k=="cu33":raw.append([NAMES[g],"정답",*[fmt(rec["truth"][m]["mean"])for m in unit_cols]])
            raw.append([NAMES[g],LABEL[k],*[fmt(rec["pred"][m]["mean"])for m in unit_cols]])
    content+=["AP*는 국소 대비를 순위로 사용하는 대용값이다. 0.50부터 0.95까지 IoU 문턱별 평균을 썼다. 보정한 검출기 신뢰도와 같지 않다. ARI·VI는 100배 하지 않았다. 검출된 대상의 ECD 오차에는 누락된 물체가 포함되지 않으므로 분포와 재현율을 함께 확인한다.",
        "## 절대값의 단위",
        table(["시험","방법","개수","면적 nm²","평균 nm","면적가중 nm","D10 nm","D50 nm","D90 nm","장단축","원형도","경계 nm","개수/µm²"],raw,2),
        "## 새 시험의 크기별 대응",
        "검증 18시야에서 얻은 구간 기준은 36.108, 67.454, 100.521, 203.380 nm다. 구간을 넘나든 일대일 적중도 첫 표에 넣고, 다음 표는 같은 크기 구간 안에서 다시 대응한다. AP와 PQ가 결측이 되는 기준은 [측정 원칙](../METRICS.md)에 기록했다."]
    for k in ("cu33","T-protect","T-refit"):
        sizes=tables["fresh"][k]["size"]
        content+=["### "+LABEL[k],bands_table(sizes),measure_table(sizes)]
    content+=["## 촬영 및 형상 조건",table(["조건","시야","기존 경계","기존 개체","기존 개수 오차","T 경계","T 개체","T 개수 오차"],
        ([LEGEND[k],v["n"],*[pct(tables["fresh"][m]["case"][k][j])for m in ("cu33","T-protect")for j in ("final_f1","instance_f1_50","count_error")]]
        for k,v in tables["fresh"]["cu33"]["case"].items())),
        "깨끗함·보통·열화는 생성기 프리셋, 등축형·주상형·나노쌍정은 형상, 단일층·접합은 배치다. 같은 시야를 여러 속성으로 분류했으므로 행 수를 독립 표본처럼 더하지 않는다.",
        "[모든 크기 구간](../../../target/cu-study/reports/0.4.37-size.csv) · [합성 시험](SYNTHETIC.md)"]
    save(HERE/"v37/MEASUREMENT.md",content)


def small(tables,guard):
    keyrows=[]
    upper=[]
    results={}
    for suite,b in tables.items():
        for k in ("r3","cu32","cu33","T-protect","T-refit"):
            s=b[k]
            a=s["tiny_audit"]
            opt=s["instances"]["omitted_small"]
            keyrows.append([NAMES[suite],LABEL[k],*[f"{a[m]['hit']}/{a[m]['n']}"for m in ("all","interior","edge")],
                pct(a["all"]["recall"]),pct(a["interior"]["recall"]),pct(a["all"]["absorbed_misses"]),
                fmt(opt["d10_shift_nm"]["mean"]),fmt(opt["d50_shift_nm"]["mean"])])
        anchor=get(SYN/suite/"anchor/summary.json")["audit"]
        trial=get(SYN/suite/"adapted.json")["results"]["T"]["trace"]
        for k,obs in [("cu33",[r for r in anchor if r["trace"]]),("T-protect",trial)]:
            if not obs:continue
            x=totals(obs)
            results[suite+"-"+k]=x
            for part in ("all","interior","edge"):
                m=x[part]
                if len(obs)==108 and not guard[suite]["diff_edges"]:assert m["hit"]==b[k]["tiny_audit"][part]["hit"]
                upper.append([NAMES[suite],LABEL[k],{"all":"전체","interior":"내부","edge":"외곽"}[part],len(obs),m["n"],
                    m["initial"],m["lost"],m["new"],m["hit"],m["possible"],m["impossible"],m["miss"],
                    pct(m["blocked_frac"])," ~ ".join(pct(y)for y in m.get("ci",[None,None]))])
    content=["# 초소형 결정립과 병합 단계의 한계",
      "검수 면적에서 얻은 초소형의 ECD는 36.108 nm 미만이다. 사진 밖이나 무효 구역에 걸친 큰 결정립의 일부가 작게 남은 경우와 내부에서 관측된 작은 결정을 나눠 본다.",
      table(["시험","방법","맞힘","내부","외곽","전체 %","내부 %","누락 중 흡수 %","D10 이동 nm","D50 이동 nm"],keyrows,2),
      "흡수는 놓친 초소형이 단일 큰 예측 안에 온전히 들어간 경우다. 이동량은 다른 조건을 고정하고 놓친 초소형만 정답에서 뺐을 때의 가상 변화다. 실제 모델의 전체 분포 오차를 뜻하지 않는다.",
      "## 초기 구역을 합치는 것만으로는 찾을 수 없는 개수",
      table(["시험","방법","범위","시야","참조","초기","잃음","회복","최종","상한","불가","누락","불가 %","95% 구간"],upper,3),
      "초기 구역을 나누지 않고 이어 붙이는 모든 방법에 대한 느슨한 상한이다. 실제로 이 적중률에 도달할 수 있다는 뜻은 아니다. 대상 1개마다 합친 영역이 IoU 0.50에 닿을 수 있는지 검사했다. 불가 %는 최종 누락 중 그 상한에조차 도달하지 못하는 비율이다. 내부와 외곽은 같은 시야에서 집계했다. 기존 모델의 연결 경로가 활성화된 시야만 해당 상한을 계산했다.",
      "[수식과 검산](../v36/UPPER.md) · [측정 결과](MEASUREMENT.md)"]
    save(HERE/"v37/SMALL.md",content)
    return results


def main():
    t,p,g=verify_tables()
    comparison(t,p,g);measurement(t);small_doc=small(t,g)
    put(SYN/"report.json",dict(token=sha(LOCK),summaries=t,contrasts=p,guard=g,upper=small_doc,
              inputs=signature([SYN/"history.json",SYN/"complete.json",Path(__file__).resolve()])))
    print("Recalculated 9,720 measurement rows and full stratification",flush=True)

if __name__=="__main__":main()
