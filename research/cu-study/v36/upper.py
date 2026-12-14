"""Upper bound for postprocessing that can union the initial regions but cannot split them."""
from pathlib import Path
import sys,os
os.environ["CUDA_VISIBLE_DEVICES"]="-1"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from common import *
import numpy as np
from scipy import ndimage as ndi
import grain_nn as nn
import metrology as mt
from grain_links import _cores
from cu_affinity import complete
from bench import limits,paired
from itertools import product
from statistics import mean

NAMES={"all":"전체","interior":"내부","edge":"잘린 구역"}


def feasible(overlap):
    # A nonempty subset is enough for this upper bound, ignoring graph constraints.
    i,j=overlap.truth_index,overlap.pred_index
    values=3*overlap.intersection-overlap.pred_area[j]
    total=np.bincount(i,weights=np.where(overlap.pred_ids[j]>0,np.maximum(values,0),0),minlength=len(overlap.truth_ids))
    return (total>=overlap.truth_area)&(overlap.truth_ids>0)


def union_only(seed,y,roi):
    if not np.array_equal(seed>0,roi) or not np.array_equal(y>0,roi):
        raise ValueError("Labels must cover the same ROI")
    ids,first,ix=np.unique(seed[roi],return_index=True,return_inverse=True)
    return bool(np.array_equal(y[roi][first][ix],y[roi]))


def trace(r,scores,y,cache=None):
    v,t=r["valid"],r["truth"]
    if cache is None:
        seeds=_cores(r["roi"].astype("u4"),scores,core=.05,singleton=.36)
        seeds=complete(seeds,r["roi"])
        s=nn.grain_overlap(seeds,t,v)
    else:
        seeds,s=cache
    assert union_only(seeds,y,r["roi"])
    end=nn.grain_overlap(y,t,v)
    assert np.array_equal(s.truth_ids,end.truth_ids) and np.array_equal(s.truth_area,end.truth_area)
    assert (s.truth_ids>0).all() and (s.pred_ids>0).all()
    ecd=2*np.sqrt(s.truth_area*r["sx"]*r["sy"]/np.pi)
    small=mt.bands(ecd,limits())==0
    possible=feasible(s)
    orig=s.matched>=0
    success=end.matched>=0
    assert not np.any((orig|success)&~possible)
    clipped_ids=np.unique(t[v&~ndi.binary_erosion(v,structure=ndi.generate_binary_structure(2,1),border_value=0)])
    cut=np.isin(s.truth_ids,clipped_ids)
    d={}
    for label,use in (("all",small),("interior",small&~cut),("edge",small&cut)):
        count=lambda subset:int((use&subset).sum())
        d[label]=dict(n=int(use.sum()),initial=count(orig),possible=count(possible),hit=count(success),
                      lost=count(orig&~success),new=count(~orig&success),retained=count(orig&success),
                      miss=count(~success),impossible=count(~possible),other=count(possible&~success))
    return d,(seeds,s)


def totals(rows,interval=True):
    result={}
    for label in NAMES:
        group=[x["trace"][label] for x in rows]
        n={k:sum(x[k]for x in group)for k in group[0]}
        assert n["initial"]-n["lost"]+n["new"]==n["hit"] and n["hit"]+n["miss"]==n["n"]
        assert n["impossible"]+n["possible"]==n["n"] and n["other"]+n["impossible"]==n["miss"]
        frac=mt.ratio(n["impossible"],n["miss"])
        n["bound"]=mt.ratio(n["possible"],n["n"])
        n["recall"]=mt.ratio(n["hit"],n["n"])
        if interval and n["miss"]:
            a=np.array([x["impossible"]for x in group])
            b=np.array([x["miss"]for x in group])
            stats=paired(a,a,b,b)
            assert abs(stats["value"]-frac)<1.e-10
            n["ci"]=stats["ci"]
        n["blocked_frac"]=frac
        result[label]=n
    return result


def check():
    rng=np.random.default_rng(36128)
    for i in range(150):
        t=rng.integers(1,8,(3,5))
        a=rng.integers(1,6,(3,5))
        v=np.ones_like(t,bool)
        over=nn.grain_overlap(a,t,v)
        potential=feasible(over)
        for j,id0 in enumerate(over.truth_ids):
            y=(t==id0)
            observed=False
            for code in range(1,32):
                z=(1<<(a-1))&code>0
                if 2*(y&z).sum()>=(y|z).sum():
                    observed=True
                    break
            assert potential[j]==observed
    y=np.array([[1,1,2,3]])
    assert union_only(y,np.array([[4,4,4,5]]),y>0)
    assert not union_only(y,np.array([[4,5,5,5]]),y>0)
    print("150 small maps vs exhaustive subsets and no-splitting check OK",flush=True)


def run(dev_cpu=False):
    from v36.report import DEV,BASE,TITLES,LINK,orig,sim_set,key,table,save,fmt,pct,spread,save_csv,OUTREP
    from v36.separate import split_graph,support_tiny
    root=BASE/"cpu" if dev_cpu else DEV
    cases=list(sim_set("tune"))
    results={}
    csv=[]
    combos=[("cu33","B2")]+[(t,c)for t in LINK for c in ("rules","B2")]+[("T","protect")]
    for t,c in combos:
        name=t+"-"+c if t!="cu33"else t
        result=[]
        for s in (SEEDS[:1] if t=="cu33"or dev_cpu else SEEDS):
            raw=[]
            if t!="cu33":
                folder=root/key(t,s)
                report=get(folder/"summary.json")
                checked(report["files"])
                ref=report["summaries"][c]["tiny_audit"]
            else:ref=get(OUT/"history/contacts/linksB.json")["summaries"]["B2"]["tiny"]
            for r in cases:
                if t=="cu33":
                    x=orig(r)
                    y=split_graph(r["roi"],x)
                else:
                    with np.load(folder/(r["id"]+".npz"),allow_pickle=False)as f:
                        x=f["links"]
                        y=f[c]
                        if c=="protect":x=support_tiny(x,f["tiny_probability"])
                block,_=trace(r,x,y)
                raw.append(dict(id=r["id"],trace=block))
            gr=totals(raw)
            for k,v in gr.items():
                assert v["n"]==ref[k]["n"] and v["hit"]==ref[k]["hit"]
                csv.append(dict(method=name,seed="cu33"if t=="cu33"else s,region=k,**{a:b for a,b in v.items()if a!="ci"},
                     low=v.get("ci",[None,None])[0],high=v.get("ci",[None,None])[1]))
            result.append(dict(seed=None if t=="cu33"else s,summary=gr,rows=raw))
        results[name]=result
        print(name,gr["all"]["impossible"],gr["all"]["miss"],gr["all"]["lost"],gr["all"]["new"],flush=True)
    put(root/"ceiling.json",dict(results=results,inputs=signature([Path(__file__).resolve(),HERE/"v36/tiny-path.md",root/"summary.json"])))
    if dev_cpu:return
    save_csv(OUTREP/"0.4.36-upper.csv",csv)
    a=results["cu33"][0]["summary"]["all"]
    text=["# 초기 구역을 합치는 것만으로 해결할 수 있는가",
          f"기존 0.4.33에서 놓친 초소형 {a['miss']}개 중 **{a['impossible']}개({pct(a['blocked_frac'])}%)**는 초기 구역을 아무리 다르게 합쳐도 IoU 0.50에 닿지 못했다. 나머지 {a['other']}개는 분리 오류, 닿지 않는 영역, 일대일 경쟁이 포함되어 있어 모두 회복 가능하다는 뜻은 아니다.",
          "0.4.36의 첫 CPU 결과를 확인한 뒤 고안한 원인 진단이다. 아래 표는 공식 검증과 같은 GPU 분할 결과의 첫 시드다. 학습한 경계 모델과 추가 후보를 다시 고르지 않는다.",
          "각 참조의 검수 면적을 A, 겹치는 한 초기 구역의 전체 검수 면적을 P, 교집합을 H라고 쓴다. 2H ≥ A + P − H가 되려면 3H − P ≥ A가 필요하다. 구역들이 겹치지 않아 양수인 3H − P를 모두 더해도 A보다 작다면 병합만으로는 도달이 불가능하다. 150개 작은 배열에서 모든 조합을 직접 계산해 수식을 확인했다. 최종 ID 하나가 여러 초기 구역을 합친 것인지도 검사했다."]
    for k,lbl in NAMES.items():
        rendered=[]
        for name,group in results.items():
            first=group[0]["summary"][k]
            rendered.append([TITLES[name],first["n"],first["initial"],first["lost"],first["new"],first["hit"],first["possible"],
                       first["miss"],first["impossible"],pct(first["blocked_frac"]),*[pct(t)for t in first["ci"]]])
        text+=["## 초소형 "+lbl,table(["방법","참조","초기 적중","잃음","새 적중","최종 적중","낙관 상한","누락","병합 불가","누락 중 %","하한","상한"],rendered)]
    rows=[]
    for name,g in results.items():
        rows.append([TITLES[name],*[spread([z["summary"][k][v]for z in g])for k in ("all","interior")for v in ("recall","bound","blocked_frac")]])
    text+=["## 반복 학습에 따른 차이",table(["방법","전체 적중 %","전체 상한 %","누락 중 불가 %","내부 적중 %","내부 상한 %","내부 누락 중 불가 %"],rows),
           "0.4.33은 한 시드, 새로운 방법은 세 시드의 평균과 표본 표준편차다. 첫 시드 표의 마지막 두 열은 초기부터 병합으로 회복할 수 없는 비율의 18시야 쌍체 복원추출 95% 구간이다. 이 계산은 서로 떨어진 구역의 병합도 허용하는 느슨한 상한이다.",
           "[시드별 수치](../../../target/cu-study/reports/0.4.36-upper.csv) · [원리와 제약](tiny-path.md) · [주 보고서](RESULTS.md)"]
    save(HERE/"v36/UPPER.md",text)


if __name__=="__main__":
    check()
    run("--cpu"in sys.argv)
