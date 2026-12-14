"""Aggregate the registered training comparisons without reading any final test outcomes."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from tables import *
from collections import Counter
from itertools import product

D=OUT/"v35"
F=D/"fields"
DRAW=int(get(OUT/"hold/lock.json")["budget"])
SUPPORT=get(OUT/"hold/review.json")["budgets"]
CORE=("hybrid","ds")
ARCHS=(*CORE,"attention","segformer","r50")
LEARN=("supervised","teacher","ssl")
BUDGETS=(10,25,50,75,100)
LABEL={"supervised":"지도","teacher":"Mean Teacher","ssl":"Cu 복원 후 지도","mask":"가림 복원","sslteacher":"Cu 복원 후 교사",
       "coco":"COCO 후 지도","cocossl":"COCO → Cu 복원 → 지도","coco-mask":"COCO → Cu 복원",
       "sim":"합성만","mixed":"합성 50%","lowmix":"합성 25%","randomize":"혼합 + 영상 무작위화","align":"혼합 + 특징 정렬",
       "simfine":"합성 → 실제","style":"실사 명암 변형","stylemix":"혼합 + 밝기 정렬",
       "pseudo":"고정 임시 라벨","uncertain":"임시 라벨 선별","consistency":"변형 일관성",
       "bce":"BCE","dice":"Dice","focal":"Focal + Dice","tversky":"BCE + Tversky","weak":"약경계 가중",
       "hard":"이진 선","unweighted":"양성 가중 제거","ohem":"어려운 화소 강조","distance":"거리 벌점",
       "cldice":"연결성 보강","deep":"개별 출력 손실"}
ARCHNAME={"r50":"ResNet50 U-Net"}
METRICS=("f1","precision","recall","weak_recall","unique","quality")
DELTA={"f1":.01,"weak_recall":.02,"precision":.02,"unique":.01}


def arch_name(a):
    return ARCHNAME.get(a,name(a))


def ident(a,m,pct=100,d=DRAW):
    return f"{a}-{m}-p{pct}-d{d}"


def pass_labels(a,b):
    return all(a[k]+v>=b[k] for k,v in DELTA.items())


def fmt_sd(r,k):
    return pct(r["mean"][k])+(" ± "+pct(r["sd"][k]) if r.get("sd",{}).get(k) is not None else "")


def load():
    doc=get(D/"summary.json")
    fields=get(F/"summary.json")
    candidate=get(F/"recommendation.json")
    checked(doc["inputs"])
    checked(fields["inputs"])
    assert candidate["inputs"]==fields["inputs"]
    return doc,fields,candidate


def compare(doc,fields):
    rows=[]
    sensitivity=[]
    for a,m,pct in product(CORE,LEARN,BUDGETS):
        k=ident(a,m,pct)
        s=ident(a,"supervised",pct)
        b=ident(a,"supervised")
        record=dict(arch=a,mode=m,pct=pct,key=k,n=doc["groups"][k]["n"])
        for level,collection in [("tile",doc["groups"]),("full",fields["groups"])]:
            def scores(key):
                return collection[key] if level=="tile" else collection[key]["primary"]
            g=scores(k)
            base=scores(b)["mean"]
            paired=scores(s)["mean"]
            record[level]=dict(**{label:g[label] for label in ("mean","sd")},
                     vs_all={q:g["mean"][q]-base[q]for q in METRICS},
                     vs_same={q:g["mean"][q]-paired[q]for q in METRICS},
                     pass_labels=pass_labels(g["mean"],base))
        cfg=SUPPORT[str(DRAW)][str(pct)]
        record.update(labels=len(cfg["indices"]),sources=len(cfg["papers"]),n_fields=cfg["fields"],valid=cfg["valid"],
               pass_both=record["tile"]["pass_labels"] and record["full"]["pass_labels"])
        rows.append(record)
    for draw in range(5):
        meta=SUPPORT[str(draw)]["25"]
        options={}
        for m in LEARN:
            ids=doc["groups"][ident("hybrid",m,25,draw)]["ids"]
            s=doc["runs"][ids[0]]
            assert s["seed"]==SEEDS[0]
            options[m]=s["dev"]
        sensitivity.append(dict(draw=draw,options=options,papers=len(meta["papers"]),fields=meta["fields"],
            valid=meta["valid"],weak=meta["weak"]))
    return dict(rows=rows,draws=sensitivity)


def total_time(info,details):
    # Show the isolated cost, including a complete pretraining chain. No double-count in the total lab ledger.
    time=info["train_s"]
    prior=info["dependency"]
    if prior:
        assert prior!=info["id"]
        time+=total_time(details[prior],details)
    return time


def groups_for(doc,a):
    entries=[(k,g) for k,g in doc["groups"].items() if g["arch"]==a and g["pct"]==100 and g["n"]==3]
    return sorted(entries,key=lambda z:-z[1]["mean"]["quality"])


def verify(doc,fields):
    jobs=doc["runs"]
    assert len({r["sha256"] for r in jobs.values()})==len(jobs)
    for key,entry in jobs.items():
        parent=entry["dependency"]
        folder=Path(entry["folder"])
        r=get(folder/"run.json")
        assert r["epoch"]==entry["epoch"]==len(r["loss"])
        assert entry["sha256"]==sha(folder/"model.pt")
        assert r["cfg"]["inputs"]==doc["inputs"] and r["cfg"]["deterministic"]
        assert r["cfg"]["labels"]==(0 if entry["mode"] in ("sim","mask","coco-mask")
               else len(SUPPORT[str(entry["draw"])][str(entry["pct"])]["indices"]))
        if parent:
            assert parent in jobs and jobs[parent]["epoch"]==32 and jobs[parent]["seed"]==entry["seed"]
            p=jobs[parent]
            assert p["sha256"]==r["cfg"]["prior_hash"]
            if entry["mode"] in ("pseudo","uncertain"):
                assert p["mode"]=="supervised" and p["pct"]==entry["pct"] and p["draw"]==entry["draw"]
        if key in fields["runs"]:
            dev=get(F/key/"summary.json")
            assert dev["model"]==entry["sha256"]
            assert all(len(x["fields"])==4 for x in dev["results"].values())
            checked(dev["files"])
    for k,g in doc["groups"].items():
        ids=g["ids"]
        if len(ids)==3:
            assert [jobs[i]["seed"] for i in ids]==list(SEEDS)
            assert k in fields["groups"]
        for stat in METRICS:
            z=[jobs[i]["dev"][stat] for i in ids]
            assert abs(mean(z)-g["mean"][stat])<1.e-12
            if len(z)>1:assert abs(stdev(z)-g["sd"][stat])<1.e-12
    counts=Counter(r["epoch"] for r in jobs.values())
    return dict(epoch_counts={str(k):v for k,v in counts.items()},n_runs=len(jobs),n_groups=len(doc["groups"]),
                seconds=sum(t["train_s"] for t in jobs.values()),field_runs=len(fields["runs"]))


def screen_rows(doc):
    selected=get(D/"screen-selection.json")
    entries=[]
    for k,group in selected.items():
        a,part=k.split("-")
        for r in group["candidates"]:
            mode=r["mode"]
            h=r["dev"]
            entries.append([arch_name(a),LABEL[mode],*[pct(h[q])for q in ("f1","precision","weak_recall","unique","quality")],
                            "통과" if r["eligible"] else "미달","연장" if mode in group["extend"] else "종료"])
    return entries


def paper_tables(doc,fields,decision):
    score_table=[]
    chain=[]
    domain=[]
    for a in ARCHS:
        for k,g in groups_for(doc,a):
            mode=g["mode"]
            f=fields["groups"][k]
            h=f["primary"]
            score_table.append([arch_name(a),LABEL[mode],fmt_sd(g,"f1"),pct(g["mean"]["weak_recall"]),
                fmt_sd(h,"f1"),*[pct(h["mean"][k]) for k in ("precision","recall","weak_recall","unique")],
                "통과" if f["eligible"] else "미달"])
            jobs=[doc["runs"][r] for r in g["ids"]]
            chain.append([arch_name(a),LABEL[mode],fmt(mean(r["train_s"]for r in jobs),1),
                          fmt(mean(total_time(r,doc["runs"]) for r in jobs),1),fmt(max(r["max_mib"] for r in jobs),0),
                          fmt(max(r["system_mib"]for r in jobs),0),fmt(jobs[0]["model_bytes"]/2**20)])
            if "sim" in f:
                z=f["sim"]
                domain.append([arch_name(a),LABEL[mode],fmt_sd(h,"f1"),pct(h["mean"]["weak_recall"]),
                              *[pct(z[k]["mean"])for k in ("final_f1","final_weak_recall","instance_f1_50","tiny","size_error","count_error")]])
    combos=[]
    for k in decision["ranking"]:
        r=decision["options"][k]
        job=doc["runs"][r["id"]]
        combos.append([arch_name(r["arch"]),LABEL[job["mode"]],f"{100*r['weight']:.0f}%",r["n"],*marks(r["score"]),
                       fmt(r["time"],2),"통과" if r["eligible"] else "미달"])
    return dict(score_table=score_table,chain=chain,domain=domain,combos=combos)


def tables_label(data):
    rows=[]
    for r in data["rows"]:
        q=r["full"]
        rows.append([arch_name(r["arch"]),LABEL[r["mode"]],str(r["pct"])+"%",r["labels"],r["sources"],r["n_fields"],
            fmt_sd(r["tile"],"f1"),fmt_sd(q,"f1"),pct(q["mean"]["precision"]),pct(q["mean"]["weak_recall"]),
            pct(q["mean"]["unique"]),delta(q["vs_same"]["f1"]),delta(q["vs_all"]["f1"]),"충족" if r["pass_both"] else "미달"])
    return rows


def cost_table(data):
    rows=[]
    for a,m in product(CORE,LEARN):
        scores=[r for r in data["rows"] if r["arch"]==a and r["mode"]==m and r["pass_both"]]
        if scores:
            first=min(scores,key=lambda v:v["labels"])
            rows.append([arch_name(a),LABEL[m],str(first["pct"])+"%",first["labels"],first["n_fields"],first["sources"],
                         pct(1-first["valid"]/SUPPORT[str(DRAW)]["100"]["valid"])+"%",pct(first["full"]["mean"]["f1"])])
        else:rows.append([arch_name(a),LABEL[m],*["—"]*6])
    return rows


def primary25(data):
    texts=[]
    for a in CORE:
        block=[r for r in data["rows"] if r["arch"]==a and r["pct"]==25]
        full=next(r for r in data["rows"] if r["arch"]==a and r["mode"]=="supervised" and r["pct"]==100)
        s=[f"{LABEL[r['mode']]} {pct(r['full']['mean']['f1'])}점" for r in block]
        texts.append(arch_name(a)+"의 25% 조건에서 전체 시야 F1은 "+", ".join(s)+f"이다. 비교 기준인 100% 지도는 {pct(full['full']['mean']['f1'])}점이다.")
    return texts


def main():
    doc,fields,decision=load()
    checks=verify(doc,fields)
    data=compare(doc,fields)
    tables=paper_tables(doc,fields,decision)
    put(D/"comparison.json",dict(checks=checks,budgets=data,generated=now()))
    leader=decision["options"][decision["challenger"]]
    g=doc["runs"][leader["id"]]
    base=decision["anchor"]
    ab=leader["score"]
    label_info=primary25(data)
    best=f"{arch_name(g['arch'])} · {LABEL[g['mode']]} · 신규 확률 {leader['weight']*100:.0f}% · {leader['n']}방향"
    sup="기존 0.4.33 실사 경로를 유지하고 별도 연구 후보로만 남긴다." if decision["selected"]=="cu33" else "검증 기준을 충족해 최종 시험 대상으로 넘긴다. 배포 여부는 별도다."
    regress=[]
    for r in data["draws"]:
        vals=r["options"]
        regress.append([r["draw"],r["papers"],r["fields"],r["valid"],*[pct(vals[k]["f1"])for k in LEARN],
            *[delta(vals[k]["f1"]-vals["supervised"]["f1"]) for k in LEARN[1:]]])
    aug=get(D/"augmentation.json")["records"]
    checks_aug=[[LABEL[m],s,v["n"],pct(v["clip_before"]),pct(v["clip_after"]),
                 fmt(v["gradient_before"]),fmt(v["gradient_after"])] for m,g in aug.items()for s,v in g.items()]
    hidden=[]
    for a in CORE:
        for m in ("supervised","teacher","ssl","consistency","pseudo","uncertain","sslteacher"):
            job=doc["runs"][doc["groups"][ident(a,m,25)]["ids"][0]]
            hidden.append([arch_name(a),LABEL[m],*marks(job["dev"])])
    body=["# 0.4.35 지도·반지도·자기지도 학습 비교",
        *label_info,
        f"검증에서 고른 새 실사 조합은 **{best}**다. 전체 시야 F1 {pct(ab['f1'])}점, 약경계 {pct(ab['weak_recall'])}%, 0.4.33 대비 각각 {delta(ab['f1']-base['f1'])}점, {delta(ab['weak_recall']-base['weak_recall'])}%p였다. "+sup,
        f"훈련 실행 {checks['n_runs']}개, 32회 완주 {checks['epoch_counts'].get('32',0)}개, 전체 사진 검증 {checks['field_runs']}개다. 동일 자료를 쓰는 3시드의 평균 ± 표본 표준편차로 표시했다. 공개 사진 검증은 2편 4시야다. 실험 횟수가 많아도 독립 시료 수가 늘지 않는다.",
        "## 1. 라벨을 얼마나 줄일 수 있었나",
        "기준은 각 구조의 100% 지도학습이다. F1과 일대일은 1점, 약경계 재현율과 정밀도는 2%p 이내 하락을 허용했다. 타일과 전체 시야가 모두 조건을 만족한 가장 작은 라벨 수를 아래에 표시한다. 비율이 커질 때마다 점수가 반드시 오르지는 않는다. 검증 비용과 새 시료의 일반화, 실제 작업 시간은 별도다.",
        table(["구조","학습","가장 낮은 비율","타일","시야","논문","유효 화소 감소","전체 F1"],cost_table(data),2),
        table(["구조","학습법","분량","타일","논문","시야","타일 F1","시야 F1","정밀도","약경계","일대일","동일량 대비","전체 지도 대비","두 기준"],tables_label(data),2),
        "표의 10%는 136개 중 14개다. 각 방법의 같은 라벨 수 대비 차이와 100% 지도 대비 차이는 전체 시야 F1 점수 차이다. 같은 논문의 모든 타일을 함께 배정하고 같은 수의 지도 갱신을 했다. 미표시 자료는 추가 178장과 해당 조건에서 가려진 훈련 타일이다. 25% 조건의 보조 영상은 280장이다.",
        "### 논문 구성을 바꾸면 어떻게 달라지나",
        table(["묶음","논문","시야","유효 화소","지도","교사","Cu 복원","교사 변화","복원 변화"],regress),
        "Hybrid 첫 시드의 25% 검증 타일 결과다. 1번을 주 묶음으로 정했다. 반복 구성이 서로 겹치므로 독립적인 5개 검증 세트로 보지 않는다.",
        "## 2. 감독 방식과 사전학습",
        "지도 기준은 양성 가중 BCE와 부드러운 거리 응답 Dice의 결합이다. 아래는 실제 훈련 라벨 100%와 합성 전용을 함께 보여 준다. 제약은 같은 구조 지도 기준에서 정밀도 2%p, 일대일 F1 1점 이내 하락이다. 합성 전용은 실제 타일에서 문턱만 정했다. COCO는 공개 탐지 모델의 ResNet50 본체를 쓴 별도 대조다.",
        table(["구조","방식","타일 F1","타일 약경계","시야 F1","정밀도","재현율","약경계","일대일","시야 제약"],tables["score_table"],2),
        "### 저라벨 조건에서 임시 라벨의 영향",
        table(["구조","방식","타일 F1","정밀도","재현율","약경계","일대일"],hidden,2),
        "25%의 첫 난수만 맞춰 보았다. 각 구조의 교사는 해당 25% 지도 대조로만 만들었다. 선택 전과 후의 양성·음성 오표시는 [임시 라벨 검토](PSEUDO.md)를 참조한다. [비지도 분할 8종](UNLABELED.md)은 별도다.",
        "## 3. 실제 사진과 합성의 차이",
        table(["구조","학습","실사 F1","실사 약경계","합성 F1","합성 약경계","ID F1","초소형 검출","중앙 ECD 오차","개수 오차"],tables["domain"],2),
        "실제 2편은 논문별, 합성은 18 Die별 평균이다. 합성 초소형은 대응 수와 참조 수를 합산한 검출률을 시드 평균했다. 합성의 번호 평가와 약경계는 실제의 판독 선과 정의가 다르다. 실제 사진에 유리한 조건을 모든 표본의 ID 분리에 유리하다고 간주하면 안 된다.",
        table(["방법","출처","장수","전 포화 %","후 포화 %","전 기울기","후 기울기"],checks_aug,2),
        "첫 시드 7회차의 8조건 1,088타일에서 회전·반전 후 정답 선, 거리 응답, 약경계와 유효 범위가 모두 일치했다. 포화는 유효 범위의 0 또는 255 비율이다. 기울기는 기준 선에서의 평활 미분 크기다. 좌표 정합이 맞아도 영상 변화량이 큰 변형은 경계를 보이지 않게 만들 수 있다.",
        "## 4. 기존 분할기와 결합",
        f"0.4.33을 재계산해 비교한 기준은 2 px F1 {pct(base['f1'])}점, 정밀도 {pct(base['precision'])}%, 약경계 {pct(base['weak_recall'])}%, 일대일 {pct(base['unique'])}점이다. 신규 확률이 100%인 경우에는 새 모델만 기존 영역 쌍 분류기로 넘겼다. 나머지는 0.4.33과 확률을 먼저 섞었다. 시간을 합산한 추정치는 초기 모델 로드를 포함하지 않는다.",
        table(["구조","방식","신규 비중","방향","F1","정밀도","재현율","약경계","일대일","중앙 초","제약"],tables["combos"],2),
        "각 구조에서 첫 시드 한 개로 확인한 호환성 실험이다. 여러 설정을 같은 검증 자료에서 비교했으므로 최종 시험 전까지 증거가 제한된다. 실사용 선택 규칙은 [전체 시야 계획](field-plan.md)에 있다.",
        "## 5. 계산 부담과 선별 기록",
        table(["구조","방식","해당 학습 초","선행 포함 초","학습 GPU MiB","메모리 상한 MiB","모델 MiB"],tables["chain"],2),
        "선행 포함 시간은 필요한 교사 또는 사전학습의 훈련 시간을 더한 값으로 모델별 독립 비용이다. 공통 사전학습을 공유하면 실제 누적 비용은 더 작다. 임시 라벨 파일 생성과 점수 검증 시간은 빠져 있다. 프로세스 작업 집합 상한은 앞선 연산을 포함할 수 있다. CPU·GPU 추론은 [0.4.34](../v34/RESULTS.md)와 최종 단독 측정을 참조한다.",
        table(["구조","조건","8회 F1","정밀도","약경계","일대일","종합","제약","결정"],screen_rows(doc),2),
        "초기 8회 선별과 32회 반복을 직접 비교해 우열을 확정하지 않는다. 첫 사전 검사에서 GPU 재생 오차를 찾아 결정 연산으로 바꿨으며 모든 정식 지도 대조를 다시 훈련했다. 29조건 선별 후에는 새 지도 대조가 아직 생성되지 않아 집계가 중단됐다. 보존한 선별 파일에 두 대조군을 보완하고 재개했다.",
        "[훈련 설정과 제외 조건](plan.md) · [문헌 검토](../LITERATURE.md) · [자료 구성](../QUALITY.md) · [사내 연구 절차](../local/README.md)"]
    save(HERE/"v35/RESULTS.md",body)
    print(checks,best,decision["selected"],flush=True)


if __name__=="__main__":main()
