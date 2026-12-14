"""One independent recalculation per seed and operating point, plus a field-linked viewer."""
from pathlib import Path
import sys,os
os.environ["CUDA_VISIBLE_DEVICES"]=""
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v36.photo_fields import *
from v36.figures import final_view
from v36.separate import risk
from audit_runs import close,check_macro,save_csv
from statistics import stdev
from viewer import *
from score import rule
from learn import pack
from v35.analysis import ident

NAMES=dict(A="A 경계",B="B 내부",C="C 거리",D="D 선 통과",E="E 거리·통과",G="G 예상 오차",V="V 약한 선")
ALTS={"primary":"유역분할","common":"공통 문턱",**DIRECTIONS}
METRICS=("f1","weak_recall","precision","recall","unique","quality")
MEANING={"f1":"경계 F1","recall":"재현율","precision":"정밀도","weak_recall":"약경계 재현율",
          "unique":"일대일 경계 F1","quality":"종합점수"}
STAND=["조건","타일 F1","0.30 F1","시야 F1","약경계","정밀도","일대일","F1 차이","약경계 차이"]
MIXED=["방법","F1","약경계","정밀도","일대일","첫 F1","첫 약경계","3시드 기준","첫 기준","초"]
FILE=FOLDER/"summary.json"


def label(k):
    if k=="cu33":return "0.4.33"
    m,v=k.split("-")
    if k=="E-pair":return "F R3 병합"
    return NAMES[m]if v=="primary"else m+" · "+ALTS[v]


def labels_table(doc,rec):
    basic=[]
    paired=[]
    groups=doc["groups"]
    a=groups["A-primary"]
    for m in MODES:
        g=groups[m+"-primary"]
        basic.append([NAMES[m],spread([rec[key(m,s)]["dev"]["f1"]for s in SEEDS]),pct(groups[m+"-common"]["mean"]["f1"]),
           *[spread([v[k]for v in g["seeds"]])for k in ("f1","weak_recall","precision","unique")],
           *[delta(g["mean"][k]-a["mean"][k])for k in ("f1","weak_recall")]])
    ref=doc["anchor"]
    paired.append(["0.4.33",*[pct(ref[k])for k in ("f1","weak_recall","precision","unique","f1","weak_recall")],
                   "기준","기준",fmt(get(BASELINE)["evaluation"]["median"],3)])
    status=lambda v:"충족"if v else "미달"
    for r in doc["selection"]["rank"]:
        k=r["label"]
        g=groups[k]
        paired.append([label(k),*[spread([v[q]for v in g["seeds"]])for q in ("f1","weak_recall","precision","unique")],
                       *[pct(g["seeds"][0][q])for q in ("f1","weak_recall")],status(r["mean_ok"]),status(r["first_ok"]),fmt(r["seconds"],3)])
    return basic,paired


def inspect(doc,master):
    rows=[]
    resources=[]
    diag=[]
    checked(doc["inputs"])
    assert len(master)==21 and len(doc["groups"])==25
    for m,s in product(MODES,SEEDS):
        i=key(m,s)
        folder=REAL/"jobs"/i
        r=get(folder/"run.json")
        assert master[i]==r and r["sha256"]==sha(folder/"model.pt")
        f=get(FOLDER/i/"summary.json")
        checked(f["files"])
        assert r["sha256"]==f["spec"]["model"] and r["dev"]["cut"]==f["cut"]
        assert r["epoch"]==32 and len(r["loss"])==32 and [v["epoch"]for v in r["history"]]==[8,16,24,32]
        close(sum(x["seconds"]for x in r["loss"]),r["train_seconds"])
        assert r["cfg"]["mode"]==m and r["cfg"]["seed"]==s
        variants=f["results"]
        assert set(variants)==set(configurations(m))
        for c,v in variants.items():
            verified=check_macro(v)
            z=doc["groups"][m+"-"+c]
            for q in METRICS:
                close(verified[q],z["seeds"][SEEDS.index(s)][q])
                close(mean(u[q]for u in z["seeds"]),z["mean"][q])
                close(stdev(u[q]for u in z["seeds"]),z["sd"][q])
            rows.append(dict(id=i,mode=m,seed=s,variant=c,cut=r["dev"]["cut"]if c=="primary"else .30 if c=="common"else None,
                       seconds=v["median"],**verified,**{q:v["macro"][q]for q in ("strong_recall","f1_1","distance_px","p95_distance_px")}))
        resources.append(dict(id=i,mode=m,seed=s,started=r["started"],ended=r["ended"],trained=r["epoch"],seconds=r["train_seconds"],
            validation_s=r["validation_seconds"],bytes=r["model_bytes"],parameters=r["params"],sha=r["sha256"],peak_mib=r["max_mib"],
            process_mib=r["process_peak_mib"],load_s=f["load"],eval_mib=f["gpu_mib"],events=len(f["events"]),
            cut=r["dev"]["cut"],**{"tile_"+k:r["dev"][k] for k in METRICS}))
    assert len(rows)==75
    for v in doc["selection"]["rank"]:
        z=doc["groups"][v["label"]]
        ref=doc["anchor"]
        meets=lambda x: (x["f1"]>=ref["f1"] and x["weak_recall"]>=ref["weak_recall"] and
                        x["precision"]>=ref["precision"]-.02 and x["unique"]>=ref["unique"]-.01)
        assert v["eligible"]==(meets(z["mean"])and meets(z["seeds"][0]))
    assert decide(doc["groups"],doc["anchor"])==doc["selection"]
    save_csv(REPORT/"0.4.36-photo-train.csv",resources)
    save_csv(REPORT/"0.4.36-photo-evals.csv",rows)
    return resources


def compare_risk(fields):
    log=[]
    for m,s in product(("G","V"),SEEDS):
        path=FOLDER/key(m,s)
        data=defaultdict(list)
        for f in fields:
            with np.load(path/(f["key"]+".npz"),allow_pickle=False)as z:
                valid=f["core"]&f["valid"]
                p=z["prob"]
                boundary=edges(z["primary"])&f["valid"]
                b=f["truth"]&f["valid"]
                miss=b&~rule.near(boundary)
                false=boundary&~rule.near(b)
                error=(miss|false)[valid]
                for q,v in [("simple",-np.abs(p-.5)),("estimated",z["error"])]:
                    data[q].append(risk(v[valid],error))
        for k,a in data.items():
            hit,w,n=[sum(r[t]for r in a)for t in ("hit","wrong","n")]
            log.append(dict(mode=m,seed=s,proxy=k,hit=hit,wrong=w,valid=n,capture=hit/w,review_precision=hit/(n*.10)))
    save_csv(REPORT/"0.4.36-photo-risk.csv",log)
    return [[NAMES[m],*(spread([z["capture"]for z in log if z["mode"]==m and z["proxy"]==p])for p in ("simple","estimated"))]for m in ("G","V")]


def pics(fs,candidate):
    bundle=[]
    all_modes=["cu33",*[t+"-primary"for t in MODES],"E-pair",candidate]
    if candidate=="E-pair":all_modes[-2]="V-soft"
    assert len(set(all_modes))==10
    old=get(OLD/"tune/cu33/result.json")
    for i,f in enumerate(fs):
        local=[]
        for j,t in enumerate(f["tiles"]):
            cut=t["xywh"]
            note=f"{f['doi']} · 시야 {i+1} · ({cut[0]}, {cut[1]})"
            item=raw_item(f,cut,f"검증 시야 {i+1} · {j+1:02d} / {len(f['tiles'])}",note,
               "첫 시드입니다. G·V 단독의 예상 오차 상위 10%는 검수용 순위입니다. 실제 오류와 일치하는지는 아래 비교표를 참조하세요.")
            local.append((item,cut))
        for k in all_modes:
            mask=None
            if k=="cu33":
                with np.load(OLD/"tune/cu33"/(f["key"]+".npz"),allow_pickle=False)as z:y=z["labels"]
                r=old["fields"][i]
            else:
                m,c=k.split("-")
                root=FOLDER/key(m,SEEDS[0])
                r=get(root/"summary.json")["results"][c]["fields"][i]
                with np.load(root/(f["key"]+".npz"),allow_pickle=False)as z:
                    y=z[c]
                    if "error"in z.files and c=="primary":
                        v=z["error"][f["valid"]&f["core"]]
                        j=len(v)-int(np.ceil(.1*len(v)))
                        mask=z["error"]>=np.partition(v,j)[j]
            assert r["key"]==f["key"]
            assert rule.counts(edges(y),f["truth"],f["valid"],f["weak"],f["core"]).tolist()==r["counts"]
            vis=panel_map(f,y,uncertain=mask)
            for item,cut in local:
                append_panel(item,cut,label(k),"F1 "+pct(r["f1"]),vis,k==candidate,mask is not None)
        bundle.extend(x for x,_ in local)
    return bundle


def main():
    d=get(FILE)
    jobs=get(REAL/"trained.json")["runs"]
    speed=inspect(d,jobs)
    fields=dev_fields()
    risk_tab=compare_risk(fields)
    s=d["selection"]
    g=d["groups"]
    a=d["anchor"]
    k=s["challenger"]
    h=g[k]["mean"]
    top=max((m+"-primary"for m in MODES),key=lambda l:g[l]["mean"]["f1"])
    basic,mixed=labels_table(d,jobs)
    old=get(OUT/"v35/fields/summary.json")["groups"][ident("hybrid","supervised",100)]["primary"]["mean"]
    keep=s["selected"]=="cu33"
    note="기존 경로를 유지한다."if keep else "다음 단계의 시험 후보로만 선정한다."
    detail=f"연구 대조는 {label(k)}이며 검증 F1 {pct(h['f1'])}점, 약경계 재현율 {pct(h['weak_recall'])}%다. 0.4.33 대비 각각 {delta(h['f1']-a['f1'])}점과 {delta(h['weak_recall']-a['weak_recall'])}%p다. {note}"
    risk_head=["조건","0.5에 가까운 순 %","예상 오차 순 %"]
    intro=["# 0.4.36 공개 사진 보조 비교",detail,
       "훈련 논문 23편의 136타일과 별도 검증 2편 4시야의 24타일을 사용했다. 보이는 선에서 내부와 거리, 가로·세로 구간 안의 선 유무, 예상 오차와 약한 선 여부를 유도했다. 양 끝점의 결정립 번호가 다르다는 뜻이 아니다. 실사진의 개수와 물리 크기 정확도는 계산하지 않았다.",
       "## 같은 유역분할 안에서 학습 목표의 효과",
       f"타일별 검증으로 고른 문턱의 시야 F1이 가장 높은 조건은 {label(top)}로 {pct(g[top]['mean']['f1'])}점이다. A의 F1은 {pct(g['A-primary']['mean']['f1'])}점이다. 0.4.35의 1출력 Hybrid 전체 지도 {pct(old['f1'])}와 차이는 {delta(g['A-primary']['mean']['f1']-old['f1'])}점이다. 출력 채널과 2배 보간의 역전파가 바뀐 영향을 줄이기 위해 이 단계의 A를 대조로 쓴다.",
       "±는 동일 조건의 3시드 표본 표준편차다. 0.30은 공통 문턱에서의 전체 시야 점수이고 타일과 시야 F1은 각 시드가 타일 종합점수로 고른 문턱이다. 마지막 두 열은 A 대비 시야 차이다.",
       table(STAND,basic),"## 고정 병합과 결합의 영향",
       "E, G, V의 확률을 기존 R3 영역 쌍 판별기에 직접 연결하거나 0.4.33의 사진 확률과 결합한다. 평균은 새 확률 25%다. 보강은 새 신호가 더 강한 곳에서만 차이의 25%를 더한다. 약한 선 가중은 이 증가분에 V의 약한 선 분류 출력을 곱한다. 초 단위는 순전파와 분할을 더한 시야 중앙값을 세 시드에서 다시 중앙값으로 집계했다. 외부 준비나 파일 저장은 제외했다.",
       table(MIXED,mixed),
       f"11개 실사용 대조 중 {sum(r['eligible']for r in s['rank'])}개가 검증에서 3시드 평균과 첫 시드의 두 조건을 만족했다. F1·약경계 비하락과 정밀도 2%p, 일대일 F1 1점 이내 하락 조건이다. 회귀용 7편 시험과 새 검증 사진은 고정 후 별도 평가한다.",
       "## 예상 오차가 큰 곳을 우선 검수할 때",
       "전체 검수 영역에서 놓친 정답 선 또는 틀린 예측 선으로 표시된 화소 중, 상위 10% 위치를 검수할 때 확인할 수 있는 비율이다. 시야마다 같은 면적 비율을 적용하고 동점은 비례 배분한 뒤 4개 시야의 화소 수를 합쳤다. 무작위 기대치는 10%다. 예상 오차의 학습 목표는 부드러운 선 확률이어서 최종 화면의 오류를 직접 가르친 것은 아니다.",
       table(risk_head,risk_tab),f"21개 훈련에 든 순수 갱신 시간은 {fmt(sum(v['seconds']for v in speed)/60,1)}분이다. 최대 할당 GPU {fmt(max(v['peak_mib']for v in speed),1)} MiB, 누적 프로세스 상한 {fmt(max(v['process_mib']for v in speed),1)} MiB다.",
       "[계획](photo-plan.md) · [학습 21개](../../../target/cu-study/reports/0.4.36-photo-train.csv) · [검증 75개](../../../target/cu-study/reports/0.4.36-photo-evals.csv) · [위험 순위](../../../target/cu-study/reports/0.4.36-photo-risk.csv) · [사진 비교](../../../target/cu-study/reports/0.4.36-photo.html)"]
    save(HERE/"v36/PHOTO.md",intro)
    metrics={q:metric(MEANING[q],"점"if q in ("f1","unique","quality")else "%",
           "공개 검증 2편에서 같은 검수 범위를 비교했습니다. 0.4.33은 기존 가중치 한 개, 나머지는 세 시드 평균과 표본 표준편차입니다.")for q in METRICS}
    bars=[]
    selected=list(dict.fromkeys(["cu33",k,*[m+"-primary"for m in MODES],"E-pair","V-soft"]))
    for name in selected:
        v=a if name=="cu33"else g[name]["mean"]
        bars.append(dict(label=label(name),mark="base" if name=="cu33"else "target"if name==k else "",
                    values={q:[v[q]*100,None if name=="cu33"else g[name]["sd"][q]*100]for q in METRICS}))
    comparison=details("학습 목표별 유역분할",grid(STAND,basic))+details("결합과 영역 병합",grid(MIXED,mixed))
    limits=bullets("주황은 기존 0.4.33, 초록은 후속 시험의 연구 대조입니다. 검증에 사용한 논문은 두 편입니다.",
        "A는 경계, B는 내부, C는 거리, D는 선 통과를 더합니다. E는 경계·거리·구간을 함께 학습합니다. G는 예상 오차를, V는 약한 선 분류를 추가합니다.",
        "영역 쌍에 R3 병합을 적용한 조건의 결과와 유역분할을 분리해 해석해야 합니다. 사진의 어두운 영역은 검수 밖입니다. 실제 결정립 ID가 없어 분할과 병합은 채점하지 않았습니다.",
        "Huang 외, Materials 2024, DOI 10.3390/ma17071638 및 Lee 외, Royal Society Open Science 2024, DOI 10.1098/rsos.240459의 CC BY 4.0 공개 사진을 회색조로 잘라 경계를 겹쳤습니다.")
    panel=final_view(REPORT/"0.4.36-photo.html",dict(items=pics(fields,k),scores=bars,metrics=metrics),title="보이는 선에서 함께 배운 정보",
        version="0.4.36  /  공개 사진",scope="보조 검증 · 2편 · 4시야 · 24타일",lead=f"{label(k)}의 약경계 재현율은 {pct(h['weak_recall'])}%입니다. 0.4.33보다 {delta(h['weak_recall']-a['weak_recall'])}%p 차이가 났습니다. "+("기존 경로를 유지합니다."if keep else "후속 시험 후보로 남깁니다."),
        value=pct(h["f1"])+"점",focus=label(k)+" · 경계 F1",base="기존 0.4.33은 "+pct(a["f1"])+"점",
        charthead="같은 시야에서 비교한 학습 목표",chartnote="선과 관련된 보조 정보가 약한 선을 더 잘 찾게 하는지 확인합니다.",
        details=comparison,choice="검증용 24타일을 빠짐없이 원본 순서로 실었습니다. 동일한 첫 시드를 사용했습니다.",
        method=limits+details("위험 순위 상위 10%에서 잡은 오류 비율",grid(risk_head,risk_tab)))
    put(FOLDER/"view.json",panel)
    print("Recomputed 21 jobs and all 75 scores",panel,flush=True)

if __name__=="__main__":main()
