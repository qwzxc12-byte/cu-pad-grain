"""Frozen development probabilities only: raw-pixel ranking and fixed-cut watershed sensitivity."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from audit_runs import *
from score import stats,rule,grow,aggregate
from domain import edges
from tables import table,save,pct,delta,fmt,spread
from v35.analysis import LABEL,arch_name
from scipy.ndimage import binary_dilation
from collections import Counter,defaultdict
import cv2
import numpy as np

D=OUT/"v35"
CACHE=D/"diagnostic"
RAW_KEYS=("ap_pixel","mse","mean_weak","mean_strong","mean_far","prevalence")
MET=("f1","precision","weak_recall","unique")


def tied_ap(x,y):
    if y.dtype!=bool or x.ndim!=1 or x.shape!=y.shape:raise ValueError("Aligned vector required")
    if not y.any():return None
    idx=np.argsort(-x,kind='stable')
    scores=x[idx]
    hit=np.cumsum(y[idx],dtype=np.int64)
    last=np.r_[np.flatnonzero(scores[:-1]!=scores[1:]),len(hit)-1]
    tp=hit[last]
    return float(np.dot(np.diff(np.r_[0,tp]),tp/(last+1))/tp[-1])


def pixels(parts):
    x,t,w,f=[np.concatenate([r[j] for r in parts]) for j in range(4)]
    if not np.isfinite(x).all() or not np.all((0<=x)&(x<=1)):raise ValueError("Invalid probability")
    assert (w<=t).all() and not (f&t).any()
    avg=lambda z: float(np.mean(x[z],dtype=float)) if z.any() else None
    return dict(ap_pixel=tied_ap(x,t),mse=float(np.mean((x.astype(float)-t)**2)),mean_weak=avg(w),mean_strong=avg(t&~w),
                mean_far=avg(f),prevalence=float(np.mean(t)),valid=len(t),positive=int(t.sum()),weak=int(w.sum()),far=int(f.sum()))


def probe(folder,record,fields,kind):
    sets=defaultdict(list)
    full=[]
    for f in fields:
        path=folder/(f["key"]+".npz")
        if sha(path)!=record["files"][path.as_posix()]:raise ValueError("Invalid score map")
        with np.load(path,allow_pickle=False) as z:
            prob=z["prob"]
            valid=f["valid"]&f["core"]
            sets[f["doi"]].append((prob[valid],f["truth"][valid],f["weak"][valid]&f["truth"][valid],
                                   (~rule.near(f["truth"]&f["valid"]))[valid]))
            y=grow(prob,f["roi"],.30)
            if kind==34:assert np.array_equal(z["common"],y)
            elif record["cut"]==.30:assert np.array_equal(z["labels"],y)
        full.append(dict(key=f["key"],doi=f["doi"],**stats(edges(y),f["truth"],f["valid"],f["weak"],f["core"])))
    common=aggregate(full)
    if kind==34 or record["cut"]==.30:
        target=record["records"]["common"] if kind==34 else record["results"]["primary"]
        for k in MET:close(common["macro"][k],target["macro"][k])
    papers={k:pixels(v)for k,v in sets.items()}
    raw={k:mean(r[k]for r in papers.values() if r[k] is not None) for k in RAW_KEYS}
    return dict(common=common["macro"],papers=papers,raw=raw)


def check():
    for x,y,expected in (([.1,.9,.5],[0,1,1],1.),([.1,.1,.1],[1,0,0],1/3),
            ([.9,.9,.8,.2],[1,0,1,0],(.5+2/3)/2),([0,0,0],[0,0,0],None)):
        x,y=np.array(x,float),np.array(y,bool)
        close(tied_ap(x,y),expected)
        close(tied_ap(x[::-1],y[::-1]),expected)
    rng=np.random.default_rng(3627)
    for _ in range(12):
        x=rng.integers(0,10,50)/10
        y=rng.random(50)>.7
        r=sum(float(y[x>=v].mean())for v in x[y])/sum(y)
        close(tied_ap(x,y),r)
    return True


def conditions():
    rule.ROOT=(DATA/"labels").resolve()
    fs=rule.field_sets("tune")
    assert len(fs)==4 and sorted({f["doi"]for f in fs})==DOIS
    return fs


def dry():
    check()
    fields=conditions()
    for arch in ("ds","hybrid"):
        parent=OUT/"v34"
        ident=get(parent/"summary.json")["rows"][arch]["ids"][0]
        loc=parent/"fields"/ident
        data=get(loc/"dev.json")
        v=probe(loc,data,fields,34)
        print("Verified fixed 0.30 masks, scores and ranking diagnostic",arch,v["common"]["f1"],v["raw"])


def calculate():
    fields=conditions()
    controls=get(D/"independent-records.json")
    assert controls["weights_checked"]==len(controls["rows"])
    sources=[Path(__file__).resolve(),HERE/"v35/diagnostic-plan.md",HERE/"score.py",HERE/"domain.py",
             D/"independent-records.json",D/"fields/summary.json"]
    stamp=signature(sources)
    outputs=[]
    cache_paths=[]
    for r in controls["rows"]:
        if "field_f1" not in r:continue
        ident=r["run"]
        folder=D/"fields"/ident
        meta=folder/"summary.json"
        task=D/"jobs"/ident/"run.json"
        done=CACHE/(ident+".json")
        cache_paths.append(done)
        signature1={**stamp,**signature([task,meta])}
        if done.exists():
            obj=get(done)
            assert obj["sources"]==signature1
            feature=obj["eval"]
        else:
            scores=get(meta)
            assert scores["model"]==r["sha256"]
            feature=probe(folder,scores,fields,35)
            put(done,dict(sources=signature1,eval=feature))
        q=get(task)["history"][-1]["options"]
        assert r["epoch"]==32 and len(q)==3
        item=dict(id=ident,arch=r["arch"],pct=r["nominal_budget"],method=r["method"],seed=r["seed"],cut=r["cut"])
        item.update(feature["raw"])
        for opt in q:item.update({f'tile_{round(opt["cut"]*100)}_{m}':opt[m]for m in MET})
        for m in MET:
            item["field_30_"+m]=feature["common"][m]
            for lvl in ("tile","field"):item[lvl+"_chosen_"+m]=r[lvl+"_"+m]
        outputs.append(item)
        if len(outputs)%20==0:print("checked fields",len(outputs),flush=True)
    assert len(outputs)==len(get(D/"fields/summary.json")["runs"])
    assert len({r["prevalence"]for r in outputs})==1
    save_csv(OUT/"reports/0.4.35-thresholds.csv",outputs)
    put(CACHE/"summary.json",dict(inputs=stamp,caches=signature(cache_paths),rows=outputs))
    return outputs


def report(out):
    groups=defaultdict(dict)
    for r in out:
        groups[r["arch"],r["pct"],r["method"]][r["seed"]]=r
    rows=[]
    shifts=[]
    for a,p,m in product(A,B,M):
        records=groups[(a,p,m)]
        base=groups[(a,p,"supervised")]
        assert sorted(records)==sorted(base)==list(SEEDS)
        h=[records[s]for s in SEEDS]
        cut=" · ".join(f"{v['cut']:.2f}"for v in h)
        avg=lambda k:pct(mean(v[k] for v in h))
        rows.append([arch_name(a),p,LABEL[m],cut,*[avg(k)for k in ("tile_30_f1","tile_chosen_f1","field_30_f1","field_chosen_f1",
                    "field_30_precision","field_30_weak_recall","ap_pixel","mean_weak","mean_far")]])
        if m=="supervised":continue
        changes=[]
        flag=False
        for metric in ("f1","weak_recall","precision"):
            a1,a2=[mean(records[s][k]-base[s][k] for s in SEEDS)for k in ("field_30_"+metric,"field_chosen_"+metric)]
            flag|=a1*a2<0 and min(abs(a1),abs(a2))>=.005
            changes.extend([delta(a1),delta(a2)])
        shifts.append([arch_name(a),p,LABEL[m],*changes,"반전" if flag else ""])
    s=["# 문턱이 달라져서 좋아진 것인가",
       "저장된 실제 사진 검증 확률에 같은 문턱 0.30을 적용했다. 선택 문턱은 세 시드 순서로 표시한다. 선택 문턱은 원래의 종합 검증 점수로 정했기 때문에 F1만 보면 더 낮을 수도 있다. 공통 문턱은 모델마다 다른 확률 분포의 영향을 받는다. 각각의 의미가 다르다.",
       "## 동일 문턱과 시드별 문턱",
       "아래 값은 3시드 평균이다. 0.30과 선택한 문턱에서의 F1은 100점, P와 약경계 재현율은 공통 문턱의 %다. 마지막 세 열은 분할 전 확률에서 구한 1 px AP, 약경계 위치 평균 확률, 2 px 초과 내부의 평균 확률이며 100배 척도다. 모든 모델의 유효 라벨 범위는 같다. 논문별 중심선 비율의 평균은 "+pct(out[0]["prevalence"])+"%다.",
       table(["구조","라벨 %","방법","선택 문턱","타일 0.30","타일 선택","시야 0.30","시야 선택","P","약경계","1 px AP","약한 선","먼 내부"],rows,4),
       "## 같은 구조·라벨의 지도학습과 비교",
       "공통 문턱과 선택 문턱에서의 차이를 나란히 두었다. F1·약경계·정밀도 중 한 항목 이상에서 차이의 부호가 바뀌고 양쪽 절댓값이 모두 0.5 이상이면 반전으로 표시했다.",
       table(["구조","라벨 %","방법","F1 공통","F1 선택","약경계 공통","약경계 선택","P 공통","P 선택","판독"],shifts,3),
       f"20개 방식 비교 중 {sum(bool(z[-1]) for z in shifts)}개에서 반전이 있었다. 타일 및 전체 시야의 점수, 분할 전 원확률과 약한 선의 평균을 분리해 해석한다. 표의 AP는 서로 다른 결정립을 맞히는 개체 AP와 다르다. 세선·쌍정·흐린 경계의 위치 불확실성에도 민감하다.",
       "[분석 기준](diagnostic-plan.md) · [전체 정식 반복의 원수치](../../../target/cu-study/reports/0.4.35-thresholds.csv) · [교호작용](INTERACTION.md)"]
    save(HERE/"v35/THRESHOLDS.md",s)
    print(len(out),"fixed-cut and raw pixel comparisons")


if __name__=="__main__":
    cv2.setNumThreads(1)
    if "--check" in sys.argv:dry()
    else:check();report(calculate())
