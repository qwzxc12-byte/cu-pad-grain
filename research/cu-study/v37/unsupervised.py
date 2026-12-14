"""Post-freeze CPU replay. Tile proposals, then the two registered full-field transfers."""
from pathlib import Path
import sys,os
os.environ["CUDA_VISIBLE_DEVICES"]="-1"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37.contrasts import *
from v35.unlabeled import propose,masked,MODELS
from history import historical_fields
from predict import write_npz,tiled,calibrated,settings,torch,evaluate_map
from score import stats,aggregate
from domain import edges
from scipy import ndimage as ndi
import cv2
from time import perf_counter

U=D/"unsupervised"
LABELS=dict(intensity="밝기 K-means",mixture="가우스 혼합",texture="질감 K-means",graph="그래프 분할",
   spectral="스펙트럼 군집",slic="SLIC",masked="복원 특징 군집",watershed="유역분할")


def direct(fields,m):
    results=[]
    edits=[]
    timings=[]
    page={}
    for f in fields:
        for tile in f["tiles"]:
            x,y,w,h=tile["xywh"]
            crop=np.s_[y:y+h,x:x+w]
            raw=f["raw"][crop]
            start=perf_counter()
            image=np.pad(raw,((0,192-h),(0,192-w)),mode="reflect")
            a=propose(image,m)
            timings.append(perf_counter()-start)
            edge=edges(a)[:h,:w]
            valid=f["valid"][crop]
            truth=f["truth"][crop]&valid
            weak=f["weak"][crop]&truth
            assert int(valid.sum())>0
            metrics=stats(edge,truth,valid,weak,full=True)
            results.append(dict(**metrics,key=tile["id"],doi=f["doi"]))
            edits.append(int(((edge!=truth)&valid).sum()))
            page[tile["id"]]=a.astype("u2")
    assert len(page)==25
    filename=U/(m+".npz")
    write_npz(filename,**page)
    values=aggregate(results)
    recompute(values,25)
    return dict(direct=values,edits=sum(edits),seconds=sum(timings),files=signature([filename]))


def transfer(fields,m):
    def op(net,patches):
        maps=[]
        for raw in patches:
            line=edges(propose(raw,m))
            score=np.exp(-.5*(ndi.distance_transform_edt(~line)/1.18)**2)if line.any()else np.zeros_like(raw)
            maps.append(score)
        return np.stack(maps).astype("f")[:,None]
    results=[]
    start=perf_counter()
    files=[]
    for f in fields:
        p=tiled(None,f["raw"],op=op)[0]
        y=calibrated(p,f["roi"],.30)
        file=U/m/(f["key"]+".npz")
        write_npz(file,labels=y,prob=p)
        files.append(file)
        results.append(evaluate_map(f,edges(y),True))
    r=aggregate(results)
    recompute(r,14)
    return dict(whole=r,files=signature(files),seconds=perf_counter()-start)


def main():
    plan,token=locked()
    assert not torch.cuda.is_available()
    settings(35173)
    cv2.ocl.setUseOpenCL(False)
    fs=historical_fields()
    choices=plan["unsup"]
    assert sorted(choices)==sorted(MODELS)
    assert verify(V35/"jobs"/f"hybrid-mask-p100-d1-s{FIRST}"/"model.pt")==masked()[1]
    dev=get(V35/"unlabeled/summary.json")
    data={}
    table1=[]
    whole=[]
    names=[]
    for m in choices:
        file=U/(m+".json")
        stamp=signature([HERE/"v35/unlabeled.py",HERE/"score.py",HERE/"predict.py",Path(__file__).resolve()])
        if file.exists():
            rec=get(file)
            assert rec["inputs"]==stamp and rec["token"]==token
            checked(rec["files"])
            if m in choices[:2]:checked(rec["full"]["files"])
        else:
            rec=dict(token=token,inputs=stamp,**direct(fs,m))
            if m in choices[:2]:rec["full"]=transfer(fs,m)
            put(file,rec)
        q=rec["direct"]["macro"]
        table1.append([LABELS[m],pct(dev["rows"][m]["f1"]),*[pct(q[k])for k in CORE],f"{rec['edits']:,}"])
        names.append(dict(method=m,level="tile",**q))
        if m in choices[:2]:
            r=rec["full"]["whole"]
            names.append(dict(method=m,level="field",**r["macro"]))
            whole.append([LABELS[m],*[pct(r["macro"][k])for k in CORE],delta_ci(paired(r,old()["cu33"]))])
        print(m,pct(q["f1"]),whole[-1][1] if m in choices[:2]else "tile",flush=True)
        data[m]=rec
    put(U/"summary.json",dict(token=token,values=data))
    save_csv(OUT/"reports/0.4.37-unsupervised.csv",names)
    best=max(data,key=lambda k:data[k]["direct"]["macro"]["f1"])
    head=["F1","정밀도","재현율","약경계","일대일"]
    doc=["# 정답을 쓰지 않은 분할의 회귀 비교",
       f"7편 25타일을 그대로 입력한 여덟 방법에서 {LABELS[best]}의 경계 F1이 {pct(data[best]['direct']['macro']['f1'])}점으로 가장 높았다. 검증에서 골랐던 두 방법만 원본 전체로도 확장했다. 이 자료에서 새 파라미터나 교사를 정하지 않았다.",
       "## 타일에 직접 적용",
       table(["방법","검증 F1",*head,"수정 px"],table1),
       "짧은 축만 반사 확장한 192 px 타일에서 제안한 번호의 경계를 검수 영역 안에서 대조했다. 수정 화소는 1 px 중심선과 불일치하는 화소 수다. 선 한 개를 수정할 때 필요한 시간이나 검수 인원은 추정하지 않는다. 타일 입력과 전체 원본을 구분한다.",
       "## 전체 시야로 확장",
       table(["방법",*head,"0.4.33과 F1 차이"],whole),
       "원본의 겹치는 타일에서 제안한 선에 거리 기반 폭을 준 뒤 0.30 유역분할을 똑같이 사용했다. 검증의 비지도 종합 1·2위다. 0.4.33은 제품 경로이며 7편 쌍체 구간은 검증된 경계 정답에 대한 비교다. 모형이 맞힌 개별 결정립이나 사람의 실제 검수 시간에 관한 증거가 아니다.",
       "[검증 조건](../v35/UNLABELED.md) · [시야와 타일](../../../target/cu-study/reports/0.4.37-unsupervised.csv)"]
    save(HERE/"v37/UNSUPERVISED.md",doc)

if __name__=="__main__":main()
