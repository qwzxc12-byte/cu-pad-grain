"""Development-only pixel ranking, no retraining and no reselection."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v35.diagnostic import conditions,probe,check,RAW_KEYS
from audit_runs import save_csv
from tables import *
import cv2

D=OUT/"v34"


def main():
    check()
    fs=conditions()
    selected=get(D/"summary.json")["rows"]
    matched=get(D/"matched.json")["rows"]
    results={}
    csv=[]
    for folder in sorted((D/"fields").iterdir()):
        if not (folder/"dev.json").is_file():continue
        meta=get(folder/"dev.json")
        r=get(D/folder.name/"run.json")
        assert r["sha256"]==meta["spec"]["model"] and r["epoch"]==32
        out=probe(folder,meta,fs,34)
        results[folder.name]=out
        csv.append(dict(id=folder.name,seed=r["cfg"]["seed"],arch=r["cfg"]["arch"],lr=r["cfg"]["lr"],
                     common_f1=out["common"]["f1"],tuned_f1=meta["records"]["tuned"]["macro"]["f1"],
                     **out["raw"]))
        print(folder.name,round(out["raw"]["ap_pixel"],5),flush=True)
    assert len(csv)==27
    assert len({r['prevalence'] for r in csv})==1
    stem="0.4.34-raw.csv"
    save_csv(OUT/"reports"/stem,csv)
    features=["ap_pixel","mean_weak","mean_strong","mean_far"]
    table1=[]
    for a,g in selected.items():
        for j,grp in enumerate(([z["id"]for z in matched[a]],g["ids"])):
            if j and g["rate"]==.0006:continue
            rows=[results[k]for k in grp]
            assert len(rows)==3
            table1.append([name(a),"0.0006" if not j else str(g["rate"]),*[spread([r["raw"][key]for r in rows])for key in features],
                           spread([r["raw"]["mse"]for r in rows],1),
                           spread([r["common"]["f1"]for r in rows])])
    x=["# 경계 확률과 문턱에 대한 추가 검산",
       "0.4.34의 결과를 확정한 뒤 검증용 2편의 저장된 27개 확률 배열을 다시 펼쳤다. 4시야씩 108개의 원래 공통 문턱 0.30 분할과 완전히 같은 번호가 나오는지 확인했다. 새 모델 선정에는 쓰지 않는다.",
       f"1 px AP는 1화소 정답 선을 원본 확률순으로 찾을 때의 평균 정밀도다. 두 논문의 평균 양성 비율은 {pct(csv[0]['prevalence'])}%다. 중심에서 2 px 이상 떨어진 배경으로 잘못 번지는지 살피기 위해 2 px를 초과한 내부의 평균 확률도 표시한다. 확률은 문턱을 적용하기 전 값이다. 정확히 선 위의 화소만 1로 둔 평균제곱오차(MSE)는 0~1, 나머지는 0~100이다. ±는 세 시드의 표본 표준편차다.",
       table(["구조","학습률","1 px AP","약한 선 확률","강한 선 확률","먼 내부 확률","MSE","공통 2 px F1"],table1,2),
       "중심선의 위치가 1화소만 달라도 AP에는 불리하다. 확률이 넓게 퍼지도록 학습한 라벨의 차이와 보정 영향을 받는다. 경계의 연결성, 결정립 ID와 크기 오차는 별도 평가해야 한다. 공통 F1은 여기서 보고한 원시 순위와 달리 유역분할을 거친 값이다.",
       "[시드별 수치](../../../target/cu-study/reports/0.4.34-raw.csv) · [방법](../v35/diagnostic-plan.md) · [기본 구조 보고서](RESULTS.md)"]
    save(HERE/"v34/PIXELS.md",x)
    put(D/"pixel-audit.json",dict(inputs=signature([Path(__file__).resolve(),HERE/"v35/diagnostic.py",
             D/"summary.json",D/"matched.json",D/"fields/summary.json"]),results=results))
    print("Full fields and ranking diagnostic checked",len(results)*len(fs))


if __name__=="__main__":
    cv2.setNumThreads(1)
    main()
