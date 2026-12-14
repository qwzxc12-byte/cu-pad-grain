"""Post-hoc error ledger on the original 7 papers. Count gains, losses, and precision penalties without rescoring thresholds."""
from pathlib import Path
import sys,os
os.environ["CUDA_VISIBLE_DEVICES"]="-1"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37.contrasts import *
from v37.real_view import historical_fields,planes
from domain import edges
from scipy.ndimage import distance_transform_edt,uniform_filter
from collections import defaultdict
from statistics import median

WATCH=("r3","cu31","cu32","cu33","v35","v36")
COMPARE=(("cu33","r3"),("cu33","cu32"),("v35","cu33"),("v36","cu33"))
LAYER=("weak","strong")


def distance(a):
    return distance_transform_edt(~a)if a.any()else np.full(a.shape,np.inf)


def summarize(items):
    return {k:sum(r[k]for r in items)for k in ("ref","matched","missed","weak_n","weak_missed","strong_n","strong_missed","pred","extra","distant")}


def main():
    fs=historical_fields()
    data={t:view(t)for t in WATCH}
    stats=[];pairs=[];shared=[];per=defaultdict(list);variation=[]
    for i,f in enumerate(fs):
        raw=f["raw"].astype("d")
        avg=lambda x:uniform_filter(x,11,mode="reflect")
        local=np.maximum(0,avg(raw*raw)-avg(raw)**2)**.5
        active=f["core"]&f["valid"]
        gt=f["truth"]&f["valid"]
        valid=active & gt
        weak=valid&f["weak"];strong=valid&~weak
        target=distance(gt)
        detect={};extra={}
        for t,z in data.items():
            profile=z["fields"][i]
            assert profile["key"]==f["key"]
            y=planes(f["key"],t)[0]
            edge=edges(y)&f["valid"]
            d=distance(edge)
            predicted=edge&active
            find=valid&(d<=2.0)
            bad=predicted&(target>2.0)
            soft=weak&~find;hard=strong&~find
            counts=profile["counts"]
            assert [int((predicted&~bad).sum()),int(predicted.sum()),int(find.sum()),int(valid.sum()),
                    int((weak&find).sum()),int(weak.sum()),int(active.sum())]==counts[:7]
            assert int((valid&(d<=1.)).sum())==profile["counts1"][2]
            row=dict(tag=t,key=f["key"],doi=f["doi"],field=i+1,ref=int(valid.sum()),matched=int(find.sum()),
                 missed=int((valid&~find).sum()),weak_n=int(weak.sum()),weak_missed=int(soft.sum()),
                 strong_n=int(strong.sum()),strong_missed=int(hard.sum()),pred=int(predicted.sum()),extra=int(bad.sum()),
                 distant=int((bad&(target>5.)).sum()))
            per[t].append(row);stats.append(row)
            detect[t]=find;extra[t]=bad
            if t=="cu33":
                for key,m in (("weak",weak),("strong",strong)):
                    x=local[m&find];err=local[m&~find]
                    variation.append(dict(field=i+1,key=f["key"],doi=f["doi"],kind=key,detected=len(x),missed=len(err),
                              hit_sd=float(np.median(x))if len(x)else None,miss_sd=float(np.median(err))if len(err)else None))
        for a,b in COMPARE:
            record=dict(after=a,before=b,key=f["key"],doi=f["doi"],field=i+1)
            for k,area in (("weak",weak),("strong",strong)):
                both=area&detect[a]&detect[b]
                gain=area&detect[a]&~detect[b]
                lose=area&~detect[a]&detect[b]
                none=area&~detect[a]&~detect[b]
                assert int(area.sum())==sum(int(q.sum())for q in (both,gain,lose,none))
                record.update({k+"_"+n:int(q.sum())for n,q in zip(("joint","gain","loss","none"),(both,gain,lose,none))})
            record["extra_delta"]=int(extra[a].sum())-int(extra[b].sum())
            pairs.append(record)
        joint=detect["r3"]|detect["cu33"]|detect["v35"]|detect["v36"]
        shared.append(dict(field=i+1,doi=f["doi"],weak=int((weak&~joint).sum()),strong=int((strong&~joint).sum())))
    totals={t:summarize(rows)for t,rows in per.items()}
    by=[]
    for t,r in totals.items():
        assert r["missed"]==r["weak_missed"]+r["strong_missed"]==r["ref"]-r["matched"]
        by.append([NAMES_REAL[t],r["weak_missed"],r["strong_missed"],r["missed"],pct(r["weak_missed"]/r["missed"]),
                      r["extra"],r["distant"],r["pred"],pct(1-r["extra"]/r["pred"])])
    delta_rows=[];changes={}
    for a,b in COMPARE:
        use=[r for r in pairs if r["before"]==b and r["after"]==a]
        assert len(use)==14
        k=("weak_gain","weak_loss","strong_gain","strong_loss","extra_delta")
        v={attr:sum(t[attr]for t in use)for attr in k}
        for q in LAYER:assert v[q+"_gain"]-v[q+"_loss"]==totals[b][q+"_missed"]-totals[a][q+"_missed"]
        assert v["extra_delta"]==totals[a]["extra"]-totals[b]["extra"]
        changes[b+"-"+a]=v
        delta_rows.append([NAMES_REAL[b]+" → "+NAMES_REAL[a],*[v[q]for q in k[:4]],f"{v['extra_delta']:+d}"])
    su={k:sum(s[k]for s in shared)for k in LAYER}
    count=[]
    for kind in LAYER:
        sample=[v for v in variation if v["kind"]==kind and v["hit_sd"]is not None and v["miss_sd"]is not None]
        count.append(["약경계"if kind=="weak"else"강경계",len(sample),
            fmt(median(r["hit_sd"]for r in sample)),fmt(median(r["miss_sd"]for r in sample)),sum(v["miss_sd"]<v["hit_sd"]for v in sample)])
    levels=[]
    for d in sorted(data["cu33"]["papers"]):
        values=[r for r in per["cu33"]if r["doi"]==d]
        row=summarize(values)
        levels.append([d,row["ref"],row["weak_n"],row["weak_missed"],row["strong_missed"],row["extra"],
           pct(data["cu33"]["papers"][d]["precision"]),pct(data["cu33"]["papers"][d]["recall"]),
           delta(data["v35"]["papers"][d]["f1"]-data["cu33"]["papers"][d]["f1"]),
           delta(data["v36"]["papers"][d]["f1"]-data["cu33"]["papers"][d]["f1"])])
    a=totals["cu33"]
    p=changes["cu33-v36"]
    intro=[
        "# 0.4.33은 어느 선을 놓쳤나",
        f"공개 사진 7편에서 약한 선은 전체 검수 선 화소의 {pct(a['weak_n']/a['ref'])}%였다. 0.4.33이 놓친 {a['missed']:,}화소 중 약한 선은 {a['weak_missed']:,}화소로 {pct(a['weak_missed']/a['missed'])}%였다. 예측 경계 중 2 px 안에 대응하는 판독선이 없는 화소도 {a['extra']:,}개였다. 약한 선을 더 찾는 동안 과검출이 어떻게 변하는지 함께 봐야 한다.",
        "이미 저장한 번호에서 경계를 다시 추출했다. 1 px와 2 px 적중 수를 거리지도로 검산했다. 전 시야에서 화소를 더한 진단이다. 기본 성적표의 논문별 균등 평균과 집계가 다르며 인접 화소를 독립 표본으로 취급하지 않는다.",
        "## 검수 선에서의 누락과 예측 선에서의 과검출",
        table(["대상","약한 누락","강한 누락","총 누락","약한 비중 %","과검출","5 px 초과","예측 전체","정밀도 %"],by),
        "5 px를 넘는 과검출은 기존 2 px 과검출의 부분집합이다. 최종 평가 허용 거리는 두 화소 그대로다. 길이와 개수가 서로 다른 선을 비교하므로 누락과 과검출의 화소 수를 일대일로 상쇄할 수 없다.",
        "## 같은 참조 화소에서 더 찾았거나 놓친 양",
        table(["비교","약한 회복","약한 손실","강한 회복","강한 손실","과검출 증감"],delta_rows),
        f"V 보강이 기존보다 더 찾은 약한 선은 {p['weak_gain']:,}화소, 다시 놓친 약한 선은 {p['weak_loss']:,}화소다. 과검출 증감은 {p['extra_delta']:+,}화소였다. 초기 R3, 0.4.33, 임시 라벨 결합, V 보강 네 가지 모두에서 누락된 지점은 약한 선 {su['weak']:,}화소와 강한 선 {su['strong']:,}화소다. 여러 모델이 같은 가중치와 병합기를 공유한다.",
        "## 출처별로 다른 실패",
        table(["논문","정답","약한 선","약한 누락","강한 누락","과검출","정밀도 %","재현율 %","Δ임시","ΔV"],levels),
        "누락·과검출·정밀도·재현율은 0.4.33 기준이다. 마지막 두 열은 0.4.33 대비 F1의 점수 변화다. 위치가 대략 맞아도 경계가 넓게 생기거나 여러 번 검출될 수 있어 일대일 F1과 점쌍 결과를 별도로 제시했다.",
        "## 국소 대비와 누락",
        table(["분류","시야 수","찾은 곳","놓친 곳","놓친 쪽이 더 낮은 시야"],count),
        "원본의 11×11 화소에서 밝기 표준편차를 구해 0.4.33이 찾은 곳과 놓친 곳의 중앙값을 각 시야 안에서 비교했다. ‘찾은 곳’과 ‘놓친 곳’은 그 시야별 중앙값의 중앙값이며 단위는 0~255 밝기 눈금이다. 해당 분류에 적중·누락이 모두 있는 시야만 이 진단에 넣었다. 밝기 질감, 실제 분리 여부, 판독 편향, 훈련과 시험 원본의 차이까지 분리한 인과 검증은 아니다.",
        "[원래 성적표](PRIMARY.md) · [논문별 민감도](SENSITIVITY.md) · [사진](../../../target/cu-study/reports/0.4.37.html) · [누락 수](../../../target/cu-study/reports/0.4.37-errors.csv) · [회복·손실](../../../target/cu-study/reports/0.4.37-gains.csv) · [명암](../../../target/cu-study/reports/0.4.37-texture.csv)"]
    save(HERE/"v37/ERRORS.md",intro)
    for k,v in [("errors",stats),("gains",pairs),("texture",variation)]:
        save_csv(OUT/"reports"/f"0.4.37-{k}.csv",v)
    put(REG/"errors.json",dict(token=sha(LOCK),inputs=signature([Path(__file__).resolve(),HERE/"v37/real_view.py",REG/"sensitivity.json"]),
                               total=totals,common=su,changes=changes,comparable=count))
    print(a,changes,su,count,flush=True)


if __name__=="__main__":main()
