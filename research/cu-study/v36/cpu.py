"""Independent device path for the first seed. CPU masks never enter the model ranking."""
from pathlib import Path
import sys,os
os.environ["CUDA_VISIBLE_DEVICES"]="-1"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v36.report import *
from domain import edges

CPU=BASE/"cpu"
FIRST=SEEDS[0]


def evaluate():
    assert not torch.cuda.is_available()
    tune=list(sim_set("tune"))
    spec=signature([*paths(),Path(__file__).resolve()])
    token=digest(json.dumps(spec,sort_keys=True).encode())
    runs={}
    for t in TAGS:
        ident=key(t,FIRST)
        folder=BASE/"jobs"/ident
        v=get(folder/"run.json")
        assert v["status"]=="complete" and v["epoch"]==v["cfg"]["epochs"]
        assert v["cfg"]["design"]==sha(BASE/"design.json")
        root=CPU/ident
        r=job(ident,t,FIRST,root,folder,"tune",options(t,FIRST),token,tune,orig,"cpu",True)
        runs[t]=dict(model=r["spec"]["model"],summary=sha(root/"summary.json"),
               variants={c:dict(seconds=median(r["elapsed"][c]),scores=s["scores"],
                interior=s["tiny_audit"]["interior"]["recall"])for c,s in r["summaries"].items()})
    put(CPU/"summary.json",dict(spec=spec,runs=runs))
    print("CPU 8 models, 144 inputs, 378 maps. CPU only. No selection.",flush=True)


def compare():
    d=get(CPU/"summary.json")
    checked(d["spec"])
    output=[]
    for t in TAGS:
        ident=key(t,FIRST)
        records=[get(folder/ident/"summary.json")for folder in (CPU,DEV)]
        a,b=records
        assert sha(CPU/ident/"summary.json")==d["runs"][t]["summary"]
        assert a["spec"]["model"]==b["spec"]["model"]==d["runs"][t]["model"]
        assert a["spec"]["device"]=="cpu" and b["spec"]["device"]=="cuda"
        for r in records:checked(r["files"])
        changes=defaultdict(list)
        residual=[]
        for f in sim_set("tune"):
            tag=f["id"]+".npz"
            with np.load(CPU/ident/tag,allow_pickle=False)as sta,np.load(DEV/ident/tag,allow_pickle=False)as acc:
                for c in options(t,FIRST):
                    ca,ga=sta[c],acc[c]
                    ed=edges(ca)^edges(ga)
                    changes[c].append((int(np.count_nonzero(ca!=ga)),int(ed.sum()),int(ed[f["valid"]].sum())))
                for key0 in ("links","wall_probability","error_probability","tiny_probability"):
                    if key0 in sta.files:residual.append(float(np.max(np.abs(sta[key0]-acc[key0]))))
        for c,z in changes.items():
            row=dict(k=t+"-"+c,seconds=median(a["elapsed"][c]),gpu=median(b["elapsed"][c]),
                peak_prob_diff=max(residual),fields=sum(n>0 for n,_,_ in z),pixels=sum(n for n,_,_ in z),
                edge=sum(n for _,n,_ in z),valid_edge=sum(n for _,_,n in z))
            x=a["summaries"][c]["scores"]
            y=b["summaries"][c]["scores"]
            for j in CORE_METRICS:row["cpu_"+j]=x[j];row["gpu_"+j]=y[j]
            output.append(row)
    assert len(output)==21
    save_csv(OUT/"reports/0.4.36-device.csv",output)
    report=["# 같은 가중치의 CPU·GPU 비교",
      "첫 시드를 훈련한 뒤 합성 검증 18시야 전체를 장치마다 따로 분할했다. CPU는 다른 모델이 GPU에서 훈련되는 동안 두 스레드로 실행했다. 후보 선정에는 GPU 검증만 사용한다. 반전 4회 추론과 영역 분할을 포함한 시야별 중앙 시간이다. 저장과 정답 대조는 제외한다. 결합 방법은 기존 확률을 재사용하므로 전체 독립 실행 시간이 아니다.",
      table(["조건","CPU 초","GPU 초","최대 확률 차이","번호 차이 시야","번호 px","경계 px","검수 경계 px","Δ개체","Δ개수 오차"],[
        [TITLES[r["k"]],fmt(r["seconds"],3),fmt(r["gpu"],3),f"{r['peak_prob_diff']:.2e}",r["fields"],r["pixels"],
         r["edge"],r["valid_edge"],delta(r["cpu_instance_f1_50"]-r["gpu_instance_f1_50"]),
         delta(r["cpu_count_error"]-r["gpu_count_error"])]for r in output]),
      "번호 차이는 실제 영역이 같아도 번호 재배열로 커질 수 있다. 경계 화소 차이와 검수 범위 내 차이를 함께 확인한다. 확률 차이는 해당 모델에 저장한 출력 채널들의 절대 차이 최댓값이다. 마지막 두 열은 CPU에서 GPU를 뺀 점수와 %p다. 0.00으로 반올림했을 때도 차이가 남을 수 있다.",
      "[원수치](../../../target/cu-study/reports/0.4.36-device.csv) · [주 결과](RESULTS.md)"]
    save(HERE/"v36/DEVICE.md",report)
    print("Compared 378 masked outputs across two devices. Different valid boundary conditions",sum(x["valid_edge"]>0 for x in output))


if __name__=="__main__":
    if "--compare"in sys.argv:compare()
    else:evaluate()
