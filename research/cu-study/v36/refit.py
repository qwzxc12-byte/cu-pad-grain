"""Fit the old contact MLP to the new E and T link distributions. Diagnostic only."""
from pathlib import Path
import sys
sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from v36.development import *
from v36.separate import _cores,_contacts
from tables import *
from tempfile import TemporaryDirectory
from grain_nn import labeled_region,read_gray
import train_cu_cost as cost
from cu_affinity import predict,variables
import traceback

LOCATION=BASE/"refit"
PREVIOUS=Path("target/verification-0.4.32/expanded")
MODES=("E","T")
PICK=("instance_f1_50","count_error","size_error","merge_excess","split_excess","tiny","final_f1")
BIN=60


def training(i):
    if i<0 or i>=720:raise ValueError("Not a training row")
    ident=f"synthetic-{640000+i}"
    row=dict(id=ident,path=PREVIOUS/ident,split="train")
    roi,v,t=labeled_region(row)
    with np.load(DATA/"sim-train"/(ident+".npz"),allow_pickle=False)as z:
        raw=z["gray"]
        if not(np.array_equal(v,z["valid"])and np.array_equal(t,z["labels"])and
            np.array_equal(raw,read_gray(row["path"]/"image.pgm"))):
            raise ValueError("Reference or image mismatch")
    settings=dict(core=(.025,.05,.085)[i%3],singleton=(.35,.5,.42)[i%3])
    return row,raw,settings


def reclassify(roi,p,parameters):
    prior=roi.astype("u4")
    regions=_cores(prior,p,core=.05,singleton=.36)
    bonds=_contacts(regions,prior,p)
    z=group_regions(regions,bonds,parameters,cutoff=.4,balance=.4,prior=.5)
    return complete(z,roi)


def examples(i,model,temp):
    row,gray,cfg=training(i)
    p=probability(model,gray)
    loc=Path(temp)
    np.save(loc/(row["id"]+".npy"),p[:8],allow_pickle=False)
    return cost.train_samples(row,loc,cfg)


def stamp(model):
    files=[Path(__file__).resolve(),HERE/"v36/refit-plan.md",HERE/"v36/development.py",HERE/"v36/separate.py",
        HERE/"v36/multi.py",DEV/"summary.json",BASE/"jobs"/model/"model.pt",DEV/model/"summary.json",
        DATA/"synth.json",TOOLS/"train_cu_cost.py",TOOLS/"grain_nn.py",TOOLS/"cu_affinity.py",TOOLS/"grain_links.py"]
    return signature(files)


def batch(model,root,start,token):
    folder=root/"batches"
    folder.mkdir(exist_ok=True,parents=True)
    cache=folder/f"matrix-{start}.npy"
    state=folder/f"matrix-{start}.json"
    if state.exists():
        spec=get(state)
        if spec["token"]!=token or sha(cache)!=spec["sha256"]:raise RuntimeError("Unverified contacts")
        return spec
    t=perf_counter()
    lengths=[]
    blocks=[]
    with TemporaryDirectory(dir=folder) as td:
        for j in range(start,start+BIN):
            x=examples(j,model,td)
            lengths.append(len(x)if x is not None else 0)
            if x is not None:blocks.append(x)
    a=np.concatenate(blocks)
    assert a.shape==(sum(lengths),35)and np.isfinite(a).all() and np.isin(a[:,-2],[0.,1.]).all() and a[:,-1].min()>=.60
    tmp=cache.with_suffix(".partial")
    with tmp.open("wb")as f:np.save(f,a,allow_pickle=False)
    os.replace(tmp,cache)
    info=dict(token=token,path=cache.as_posix(),sha256=sha(cache),lengths=lengths,counts=len(a),first=start,
              diff=int(a[:,-2].sum()),confidence=float(a[:,-1].sum(dtype=float)),seconds=perf_counter()-t)
    put(state,info)
    print(root.name,start+BIN,info["counts"],round(info["seconds"],2),flush=True)
    return info


def fit(tag,s):
    ident=key(tag,s)
    folder=LOCATION/ident
    folder.mkdir(exist_ok=True,parents=True)
    fp=folder/"fit.json"
    file=folder/"parameters.json"
    sources=stamp(ident)
    token=digest(json.dumps(sources,sort_keys=True).encode())
    if fp.exists():
        rec=get(fp)
        assert rec["inputs"]==sources and rec["sha256"]==sha(file)
        return rec
    if (HERE/"v37/freeze.json").exists():raise RuntimeError("Already frozen")
    start=now()
    log(LOCATION/"events.jsonl",dict(event="start",id=ident,at=start))
    net=decode_model(BASE/"jobs"/ident)
    torch.cuda.reset_peak_memory_stats()
    blocks=[batch(net,folder,i,token)for i in range(0,N,BIN)]
    del net
    torch.cuda.empty_cache()
    gc.collect()
    n=sum(x["counts"]for x in blocks)
    assert sum(len(x["lengths"])for x in blocks)==720
    with TemporaryDirectory(dir=folder)as scratch:
        data=np.lib.format.open_memmap(Path(scratch)/"records.npy",mode="w+",dtype="f",shape=(n,35))
        idx=0
        for b in blocks:
            t=np.load(b["path"],mmap_mode="r",allow_pickle=False)
            data[idx:idx+len(t)]=t
            idx+=len(t)
        assert idx==len(data)
        data.flush()
        train0=perf_counter()
        params=cost.fit(data,s)
        elapsed=perf_counter()-train0
        del data
    put(file,cost.serialize(params))
    fresh=load_cost(get(file))
    for k,q in zip(params[:2],fresh[:2],strict=True):assert np.array_equal(k,q)
    assert np.array_equal(predict(t[:100,:33],params),predict(t[:100,:33],fresh))
    dest=dict(id=ident,inputs=sources,seed=s,arch=tag,sha256=sha(file),bytes=file.stat().st_size,cases=720,
            n=n,positive=sum(b["diff"]for b in blocks),mean_purity=sum(b["confidence"]for b in blocks)/n,
            training_s=elapsed,extract_s=sum(b["seconds"]for b in blocks),started=start,ended=now(),
            peak_mib=torch.cuda.max_memory_allocated()/2**20,process_mib=process_memory(),
            used=sum(int(v>0)for b in blocks for v in b["lengths"]),token=token,epochs=12)
    put(fp,dest)
    log(LOCATION/"events.jsonl",dict(event="fit",id=ident,at=now(),sha=dest["sha256"]))
    return dest


def recheck(rec):
    ident=rec["id"]
    home=LOCATION/ident
    root=home/"dev"
    params=load_cost(get(home/"parameters.json"))
    previous=rows(DEV/ident,"B2",18)
    current=[]
    src=[]
    for f,old in zip(sim_set("tune"),previous,strict=True):
        assert old["id"]==f["id"]
        path=DEV/ident/(f["id"]+".npz")
        spec=get(DEV/ident/"summary.json")
        assert spec["files"][path.as_posix()]==sha(path)
        with np.load(path,allow_pickle=False)as z:
            p=z["links"]
            assert np.array_equal(split_graph(f["roi"],p),z["B2"])
        y=reclassify(f["roi"],p,params)
        dest=root/path.name
        if dest.exists():
            with np.load(dest,allow_pickle=False) as z:
                assert np.array_equal(y,z["labels"])and str(z["model"])==rec["sha256"]
        else:write_npz(dest,labels=y,model=rec["sha256"])
        src.append(dest)
        current.append(measure_label(f,y))
    result=dict(files=signature(src),old=statistics_for(previous),new=statistics_for(current),rows=current,
                paired=compare_sim(current,previous))
    put(home/"dev.json",result)
    return result


def check():
    row,raw,config=training(0)
    data=cost.train_samples(row,S33/"synth/linksB",config)
    matrix=np.load(S33/"synth-fit/linksB/examples.npy",mmap_mode="r",allow_pickle=False)
    assert np.array_equal(matrix[:len(data)],data)
    print("First field replays",len(data),"observations exactly",flush=True)
    for j in [-1,720,740000]:
        try:training(j)
        except ValueError:pass
        else:raise AssertionError("Bad role")
    f=next(sim_set("tune"))
    p=orig(f)
    assert np.array_equal(split_graph(f["roi"],p),reclassify(f["roi"],p,parameters()))
    print("Scale, training guard and B2 replay verified",flush=True)


def main():
    assert get(DEV/"summary.json")["selection"]["chosen"]
    checked(get(DEV/"summary.json")["inputs"])
    checked(get(DATA/"synth.json"))
    verify={}
    registry=[]
    counts=[]
    closed=[]
    for tag,s in product(MODES,SEEDS):
        ident=key(tag,s)
        try:
            rec=fit(tag,s)
            result=recheck(rec)
        except Exception:
            log(LOCATION/"events.jsonl",dict(event="failure",id=ident,at=now(),error=traceback.format_exc()[-2000:]))
            raise
        verify[ident]=dict(fit=rec,changes=result["paired"],old=result["old"],new=result["new"])
        registry.append({**{k:v for k,v in rec.items()if k!="inputs"},
                         **{q+"_"+k:v for q in ("new","old")for k,v in result[q]["scores"].items()}})
        counts.append([tag,s,rec["used"],f"{rec['n']:,}",pct(rec["positive"]/rec["n"]),fmt(rec["extract_s"],1),fmt(rec["training_s"],1),
                       *[delta(result["paired"][k]["diff"])for k in PICK]])
        print(ident,*counts[-1][-7:],flush=True)
    for tag in MODES:
        vals=[verify[key(tag,s)]for s in SEEDS]
        for k in PICK:
            pre=[x["old"]["scores"][k]for x in vals]
            post=[x["new"]["scores"][k]for x in vals]
            close(mean(pre),get(DEV/"summary.json")["groups"][tag+"-B2"]["mean"][k])
            changes=[q-p for p,q in zip(pre,post)]
            names=["결정립 F1","개수 오차","중앙 지름 오차","병합","분할","초소형","경계 F1"]
            first=vals[0]["changes"][k]
            closed.append([tag,dict(zip(PICK,names))[k],spread(pre),spread(post),spread(changes),delta(first["diff"]),
                    " ~ ".join(delta(x)for x in first["diff_ci"])])
        for q in ("interior","edge"):
            pre=[x["old"]["tiny_audit"][q]["recall"]for x in vals]
            post=[x["new"]["tiny_audit"][q]["recall"]for x in vals]
            changes=[v-u for v,u in zip(post,pre)]
            closed.append([tag,"초소형 내부"if q=="interior"else"초소형 검수 외곽",spread(pre),spread(post),spread(changes),delta(changes[0]),"별도"])
    save_csv(OUT/"reports/0.4.36-contacts.csv",registry)
    text=["# 영역 쌍 분류기를 함께 바꿔야 하나",
        "0.4.33에서 훈련한 분류기를 그대로 사용하는 것과, 연결 확률을 예측한 망마다 같은 방법으로 영역 쌍 분류기를 다시 학습하는 것을 비교했다. 고정한 검증 시야 18개에서 같은 연결 출력과 문턱을 쓴다. 분류기는 훈련 시야 720개에서만 적합했다. 합성 실험과 기존 순위는 바꾸지 않았다.",
        table(["조건","지표","기존 분류기","재학습","쌍체 차이","첫 시드","첫 시드 95% 구간"],closed,2),
        "세 시드 평균과 표본 표준편차다. 차이는 재학습에서 기존 분류기를 뺀 값이다. 병합·분할은 검수 100개당 초과 수다. 나머지는 100점 또는 %다. 개수·중앙 지름 오차와 병합·분할은 작을수록 좋다. 첫 시드의 차이 구간은 시야 단위 10,000회 쌍체 복원추출로 계산했다.",
        "## 모든 학습",table(["조건","시드","시야","학습 쌍","분리 %","수집 초","적합 초","개체","개수","중앙","병합","분할","초소형","경계"],counts),
        "개체 이후는 차이다. 같은 시야에서 많은 접촉을 낼 수 있다. 접촉의 수만큼 독립 시료가 늘어나는 것은 아니다. 신경망이 학습한 사진에 다시 분류기를 맞췄기 때문에 분포 변화에 약할 가능성이 있다. 새 후보를 추가 선정하는 데 쓰지 않는다.",
        "[계획](refit-plan.md) · [개별 수치](../../../target/cu-study/reports/0.4.36-contacts.csv) · [주 비교](RESULTS.md)"]
    save(HERE/"v36/REFIT.md",text)
    put(LOCATION/"summary.json",dict(time=now(),runs=verify))
    print("Verified 6 paired contact fits",flush=True)


if __name__=="__main__":
    check()
    if "--check"not in sys.argv:main()
