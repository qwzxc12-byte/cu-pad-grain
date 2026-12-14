"""Six recorded detector signals, one specimen. No ground-truth boundary is available for these coordinates."""
from pathlib import Path
import sys,os
os.environ["CUDA_VISIBLE_DEVICES"]="-1"
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v37.decision import *
from v37.review_counts import outline,H
from viewer import png,STATIC,grid,details,bullets

CHANNELS={"LowerLeft":"아래 왼쪽","LowerCentre":"아래 중앙","LowerRight":"아래 오른쪽",
          "UpperLeft":"위 왼쪽","UpperRight":"위 오른쪽","mean":"아래 3개 평균"}
MODELS=("cu33","r3","cu32","v35","v36","V","ds","resnet","hybrid","segformer","ssl","pseudo")
ROUTE={"cu_affinities":"연결","cu_microscope":"현미경","standard":"기본","reference_texture":"R3 복귀",
       "reference_fragmentation":"R3 복귀","multiscale":"다중 배율","watershed":"유역분할"}


def main():
    _,token=locked()
    summary=get(REVIEW/"assessed.json")
    assert token==summary["token"]
    facts=summary["results"]
    source=get(H/"package.json")
    pictures=[]
    table_data=[]
    registered={}
    for method in MODELS:
        pack=get(REVIEW/"external"/method/"summary.json")
        checked(pack["files"])
    for k,title in CHANNELS.items():
        ident="Cios-"+k
        meta=source["manifest"][ident]
        assert meta["doi"]=="10.5281/zenodo.17079414"and meta["shape"]==[704,1024]
        file=H/"signals"/(ident+".npz")
        verify(file)
        with np.load(file,allow_pickle=False)as z:raw=z["raw"]
        assert digest(raw.tobytes())==meta["pixels"]
        q=dict(id=ident,label=title,image=png(raw),models={})
        for method in MODELS:
            ref=facts[method]["camera"][ident]
            path=REVIEW/"external"/method/(ident+".npz")
            with np.load(path,allow_pickle=False)as data:
                y=data["labels"]
                route=json.loads(str(data["trace"]))["route"]
            assert y.shape==raw.shape
            counts=np.bincount(y.ravel().astype(np.int64))
            edge=outline(y)
            inside=edge[1:-1,1:-1]
            assert np.count_nonzero(counts[1:])==ref["pieces"]
            assert np.count_nonzero(inside)==ref["line"] and abs(float(inside.mean())-ref["rate"])<1e-12
            assert np.isclose((int(counts[1:].max())if len(counts)>1 else 0)/y.size,ref["largest"])
            assert np.isclose(int(counts[0])/y.size,ref["unassigned"])
            assert route==facts[method]["traces"][ident]["route"]
            blob=png(edge.astype("u1")*255)
            # Many routes intentionally share identical output. Embed each mask only once.
            h=digest(edge.tobytes())
            if h in registered:assert registered[h]==blob
            registered[h]=blob
            q["models"][method]=dict(map=h,path=ROUTE[route],pieces=ref["pieces"],edge=ref["rate"]*100,
                       largest=ref["largest"]*100,empty=ref["unassigned"]*100)
            table_data.append([title,NAMES_REAL[method],ROUTE[route],ref["pieces"],pct(ref["rate"],3),pct(ref["largest"]),pct(ref["unassigned"])])
        pictures.append(q)
    assert len(table_data)==72
    items=[p["models"]["cu33"]["pieces"]for p in pictures]
    assert min(items)==1 and max(items)==2016 and sum(t["models"]["cu33"]["path"]=="현미경"for t in pictures)==2
    data=dict(pictures=pictures,models={k:NAMES_REAL[k]for k in MODELS},rasters=registered)
    content=details("검출기 6조건과 모델별 전체 수치",grid(["위치","모델","적용 경로","예측 구역","선 비율 %","최대 비중 %","미배정 %"],table_data))
    base=read(STATIC/"frame.html")
    mast=base[base.index("<header>"):base.index("<main")].replace("@@VERSION@@","0.4.37  /  검출기 차이")
    template=read(STATIC/"camera.html")
    for k,v in dict(STYLE=read(STATIC/"frame.css"),MAST=mast,DETAILS=content,SCRIPT=read(STATIC/"camera.js")).items():template=template.replace("@@"+k+"@@",v)
    assert template.count("@@")==2
    doc=template.replace("@@DATA@@",json.dumps(data,ensure_ascii=False,allow_nan=False,separators=(",",":")))
    out=REP/"0.4.37-camera.html"
    out.write_text(doc,encoding="utf8",newline="\n")
    report=dict(token=token,path=out.as_posix(),sha=sha(out),size=out.stat().st_size,models=len(MODELS),channels=len(pictures),
              unique_masks=len(registered),inputs=signature([REVIEW/"assessed.json",Path(__file__).resolve(),STATIC/"camera.js",STATIC/"camera.html"]))
    put(D/"0.4.37-camera-view.json",report)
    print("Verified 72 views",report["sha"],report["size"],report["unique_masks"],flush=True)


if __name__=="__main__":main()
