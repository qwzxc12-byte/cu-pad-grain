"""Check CPU pilot telemetry and early-versus-final rank stability without changing choices."""
from pathlib import Path
import sys,os
os.environ["CUDA_VISIBLE_DEVICES"]=""
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v36.report import *
from v36.figures import panel
from scipy.stats import spearmanr

PILOT=BASE/"pilot"
KEYS=("final_f1","instance_f1_50","tiny","merge_excess","split_excess","count_error","size_error")


def run():
    meta=get(PILOT/"summary.json")
    end="--pilot-only"not in sys.argv
    results=[]
    csv=[]
    raw={}
    order=[]
    contrast=[]
    if end:
        d=get(DEV/"summary.json")
    dev=list(sim_set("tune"))
    for t in TAGS:
        name=key(t,SEEDS[0])
        early=meta["runs"][name]
        root=PILOT/"fields"/name
        doc=get(root/"summary.json")
        assert doc["spec"]["device"]=="cpu"and doc["spec"]["token"]==meta["stamp"]
        checked(doc["files"])
        for label,v in early["cond"].items():
            k=t+"-"+label
            rows0=rows(root,label,18)
            for case,r in zip(dev,rows0,strict=True):
                with np.load(root/(case["id"]+".npz"),allow_pickle=False)as z:
                    y=z[label]
                    assert np.array_equal(y>0,case["roi"])
                    mask=panel(case,y,r,z["error_probability"] if "error_probability"in z.files else None)
                    assert (mask[case["valid"]]>0).all()
            scores=statistics_for(rows0)
            assert scores["scores"]==v
            cpu=early["secs"][label]
            out=dict(id=name,method=k,seconds=cpu,**v)
            results.append([TITLES[k],*[pct(v[j])for j in KEYS],fmt(cpu,3)])
            if end:
                final=d["groups"][k]["seeds"][0]
                for q in KEYS:
                    out[f"final_{q}"]=final[q]
                    out[f"change_{q}"]=final[q]-v[q]
                contrast.append([TITLES[k],*[delta(out[f"change_{q}"])for q in KEYS]])
            raw[k]=out
            csv.append(out)
    assert len(raw)==21
    print("Verified 8 screens. 21 variants x 18 full outputs.",flush=True)
    if not end:return
    save_csv(OUTREP/"0.4.36-pilot.csv",csv)
    rank=[]
    for key1,title in [("final_f1","경계"),("instance_f1_50","결정립")]:
        for names,label in [([a+"-wall"for a in "ABCDEG"],"무작위·공통 유역분할"),([a+"-B2"for a in "DEGWT"],"학습 병합")]:
            start=[raw[x][key1]for x in names]
            last=[raw[x]["final_"+key1]for x in names]
            rank.append([label,title,len(names),TITLES[names[np.argmax(start)]],TITLES[names[np.argmax(last)]],
                           fmt(float(spearmanr(start,last).statistic),3)])
    cpu_epochs=get(BASE/"smoke/result.json")["times"]
    accel=get(BASE/"fast/result.json")["times"]
    up=get(BASE/"smoke/upsample.json")
    assert len(up["stats"])==12
    powers=[]
    for t,v in cpu_epochs.items():
        rate=accel[t]["seconds"]
        powers.append([t,fmt(v["seconds"],3),fmt(rate,3),fmt(v["seconds"]/rate),fmt(v["peak_mib"],1),fmt(accel[t]["peak_mib"],1)])
    head=["분할 방법","경계","개체","초소형","병합","분할","개수 오차","중앙 오차"]
    report=["# 4회 선별만으로 판단할 수 있나",
        "첫 시드의 4회 저장 시점만 따로 보존해 CPU에서 검증 18시야를 다시 분할했다. 학습 초기에 사용할 수 있는지와 예측이 정상인지 확인하는 용도로 사용했다. 4회에 뒤처진 방법도 모두 본 비교에 남겼다.",
        table(["대상","기준","조건 수","4회 선두","정식 첫 시드 선두","순위 상관"],rank,2),
        "순위 상관은 Spearman 계수다. 비교할 조건 수가 적고 설계와 목표가 다른 후보들이 섞여 있다. 4회는 CPU, 마지막 시점은 GPU에서 평가했다. 따라서 두 값의 차이에는 장치 영향도 들어간다.",
        "## 첫 시드 4회",table([*head,"CPU 초"],results),
        "CPU 초는 4방향 순전파와 분할의 18시야 중앙값이다. 두 망을 섞는 경우에는 미리 계산한 0.4.33 확률의 시간이 빠져 있어 독립 실행 시간으로 사용할 수 없다. CPU 측정 동안 GPU에서 다른 조건이 훈련 중이었다. 2 px 경계와 개체 F1은 100점, 초소형은 재현율 %, 병합과 분할은 참조 100개당 초과 수, 개수와 중앙은 절대상대오차 %다. 중앙 지름이 여러 배 커지면 상대오차도 100%를 넘는다.",
        "## 같은 첫 시드에서 마지막 회와의 차이",
        "마지막 회에서 4회를 뺀 점수와 %p다. W와 T는 16회, 나머지는 32회가 마지막이다.",table(head,contrast),
        "## 학습 연산 검증",table(["조건","기존 초","가중합 초","배속","기존 MiB","가중합 MiB"],powers),
        "2배 보간의 역전파를 같은 축 순서로 더하는 방법을 적용했다. 20배치의 짧은 기기 점검이다. 사용량은 PyTorch가 할당한 최댓값이다. 라이브러리의 결정적 연산과 비교했으며 BF16 수치 반올림으로 차이가 남는다. 실제 평가 시에는 기존 PyTorch 모듈을 사용한다. 서로 다른 기기와 조건에서 같은 배속을 보장하지 않는다.",
        "[시드와 측정값](../../../target/cu-study/reports/0.4.36-pilot.csv) · [주 결과](RESULTS.md)"]
    save(HERE/"v36/PILOT.md",report)

if __name__=="__main__":run()
