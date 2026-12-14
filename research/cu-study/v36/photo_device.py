"""CPU inference on public development images only. No recomputation of GPU selections."""
from pathlib import Path
import sys,os
os.environ["CUDA_VISIBLE_DEVICES"]="-1"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v36.photo_fields import *
from tables import *
from audit_runs import save_csv,close

CPU=REAL/"cpu"
FIRST=SEEDS[0]
TOKEN_PATH=CPU/"standalone.json"


def standalone():
    assert not torch.cuda.is_available()
    contents=dependencies()
    stamp=signature([*contents,Path(__file__).resolve()])
    token=digest(json.dumps(stamp,sort_keys=True).encode())
    cases=dev_fields()
    values={}
    for m in MODES:
        ident=key(m,FIRST)
        values[m]=run_job(m,FIRST,cases,STD,CPU/ident,token,"cpu")
    put(TOKEN_PATH,dict(token=token,inputs=stamp,results=values))
    print("Finished 28 first-seed CPU fields and 56 watershed maps.",flush=True)


def compare():
    d=get(FOLDER/"summary.json")
    stand=get(TOKEN_PATH)
    checked(stand["inputs"])
    cases=dev_fields()
    name=d["selection"]["challenger"]
    mode,var=name.split("-")
    title=[]
    audit=[]
    for m in MODES:
        ident=key(m,FIRST)
        cpu=stand["results"][m]
        gpu=get(FOLDER/ident/"summary.json")
        assert cpu["spec"]["model"]==gpu["spec"]["model"]and cpu["spec"]["device"]=="cpu"
        checked(cpu["files"]);checked(gpu["files"])
        tag=STD if m!=mode else (*STD,var)
        source=defaultdict(list)
        for i,f in enumerate(cases):
            k=f["key"]
            with np.load(CPU/ident/(k+".npz"),allow_pickle=False)as a,np.load(FOLDER/ident/(k+".npz"),allow_pickle=False)as b:
                gap=float(np.max(np.abs(a["prob"]-b["prob"])))
                for op in tag:
                    if op in STD:y=a[op]
                    else:
                        base=anchor35(f)[0] if op!="pair" else None
                        y=segment_photo(f,a["prob"],cpu["cut"],op,base,a["weak"]if m=="V"else None)
                    z=b[op]
                    edge=edges(y)^edges(z)
                    base_row=gpu["results"][op]["fields"][i]
                    assert base_row["key"]==k
                    comp=evaluate_map(f,edges(y),True)
                    source[op].append(comp)
                    if op in STD:
                        close(comp["f1"],cpu["results"][op]["fields"][i]["f1"])
                    audit.append(dict(model=m,operator=op,key=k,doi=f["doi"],peak_abs=gap,changes=int((y!=z).sum()),
                        edge=int(edge.sum()),reviewed=int((edge&f["valid"]&f["core"]).sum()),F1_cpu=comp["f1"],F1_gpu=base_row["f1"]))
        for op in tag:
            rows=[v for v in audit if (v["model"],v["operator"])==(m,op)]
            assert len(rows)==4
            ref=aggregate(source[op])["macro"]
            unit=gpu["results"][op]["macro"]
            title.append([m,op,f"{max(v['peak_abs'] for v in rows):.2e}",sum(v["changes"]for v in rows),
                        sum(v["edge"]for v in rows),sum(v["reviewed"]for v in rows),
                        delta(ref["f1"]-unit["f1"]),delta(ref["weak_recall"]-unit["weak_recall"]),
                        fmt(cpu["results"][op]["median"],3)if op in STD else "—",
                        fmt(gpu["results"][op]["median"],3)if op in STD else "—"])
    save_csv(OUT/"reports/0.4.36-photo-device.csv",audit)
    save(HERE/"v36/PHOTO-DEVICE.md",["# 공개 사진 보조 모델의 장치별 차이",
       "첫 시드의 7가지 방법으로 4시야 각각을 CPU 두 스레드와 GPU에서 나눴다. 사진의 번호 차이는 순서를 다시 매길 때도 발생하므로 실제 경계 차이도 비교한다. 두 장치에서 차이가 있을 때 후보 순위는 원래 GPU 결과 그대로다.",
       table(["조건","분할","선 확률 최대 차이","번호 px","경계 px","검수 px","ΔF1","Δ약경계","CPU 초","GPU 초"],title,2),
       "primary는 타일에서 선택한 문턱, common은 공통 0.30이다. 시간은 시야당 순전파와 유역분할 중앙값이다. 다른 측정이 진행 중인 같은 PC에서 관측했다. CPU에서 GPU를 뺀 점수와 %p를 표시했다.",
       f"추가로 사전 선정한 연구 대조 {name}의 병합까지 대조했다. 0.4.33의 원본 확률이 필요한 결합은 두 장치에 같은 저장 확률을 써서 새 모델에 의한 차이를 분리했다. 전체 앱의 장치 호환성 시험과 구분한다.",
       "[시야별 원수치](../../../target/cu-study/reports/0.4.36-photo-device.csv) · [공개 사진 비교](PHOTO.md)"])
    print("Compared 60 maps. Reviewed edge differences",sum(v["reviewed"]for v in audit),flush=True)


if __name__=="__main__":
    if "--compare"in sys.argv:compare()
    else:standalone()
